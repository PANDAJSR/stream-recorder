use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use reqwest::{blocking::Client, header::IF_NONE_MATCH, StatusCode};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use url::Url;

#[derive(Clone, Default)]
pub struct Config {
    pub webdav: String,
    pub username: String,
    pub password: String,
    pub folder: String,
    pub vps: String,
    pub token: String,
    pub stream_key: String,
    pub queue_dir: Option<PathBuf>,
}

impl Config {
    pub fn enabled(&self) -> bool {
        !self.webdav.is_empty() && !self.vps.is_empty()
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct SessionInfo {
    pub id: String,
    pub started_at: DateTime<Utc>,
    pub stream_key: String,
    pub live_url: String,
}

#[derive(Deserialize, Serialize)]
pub struct SegmentJob {
    pub path: PathBuf,
    pub sequence: u32,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Destination {
    webdav: String,
    folder: String,
    viewer: String,
}

impl From<&Config> for Destination {
    fn from(config: &Config) -> Self {
        Self {
            webdav: config.webdav.clone(),
            folder: config.folder.clone(),
            viewer: config.vps.clone(),
        }
    }
}

#[derive(Deserialize, Serialize)]
enum Phase {
    Lookup,
    PutUnconfirmed(DateTime<Utc>),
    Uploaded,
    Register(String),
}

#[derive(Deserialize, Serialize)]
struct PendingSegment {
    session: SessionInfo,
    destination: Destination,
    job: SegmentJob,
    phase: Phase,
}

impl PendingSegment {
    fn checkpoint_path(&self, directory: &Path) -> PathBuf {
        directory.join(format!("{}-{:05}.json", self.session.id, self.job.sequence))
    }

    fn checkpoint(&self, directory: Option<&Path>) {
        let Some(directory) = directory else { return };
        let save = || -> Result<()> {
            fs::create_dir_all(directory)?;
            let mut file = tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(&mut file, self)?;
            file.flush()?;
            file.as_file().sync_all()?;
            file.persist(self.checkpoint_path(directory))?;
            Ok(())
        };
        if let Err(error) = save() {
            log_error("保存上传队列", &self.job.path, &error);
        }
    }
}

enum Message {
    Segment(PendingSegment),
    Finish(DateTime<Utc>),
}

pub struct Uploader {
    sender: Option<Sender<Message>>,
    config: Config,
    session: SessionInfo,
}

impl Uploader {
    pub fn new(config: Config, session: SessionInfo) -> Self {
        let sender = config.enabled().then(|| {
            let (sender, receiver) = mpsc::channel();
            let worker_config = config.clone();
            let worker_session = session.clone();
            thread::spawn(move || run(worker_config, worker_session, receiver, Vec::new()));
            sender
        });
        Self {
            sender,
            config,
            session,
        }
    }

    pub fn submit(&self, job: SegmentJob) {
        if let Some(sender) = &self.sender {
            let pending = PendingSegment {
                session: self.session.clone(),
                destination: Destination::from(&self.config),
                job,
                phase: Phase::Lookup,
            };
            pending.checkpoint(self.config.queue_dir.as_deref());
            let _ = sender.send(Message::Segment(pending));
        }
    }

    pub fn resume(config: Config) {
        let Some(directory) = config.queue_dir.as_deref().filter(|_| config.enabled()) else {
            return;
        };
        let Ok(files) = fs::read_dir(directory) else {
            return;
        };
        let mut sessions = BTreeMap::<String, Vec<PendingSegment>>::new();
        let destination = Destination::from(&config);
        for file in files
            .flatten()
            .filter(|file| file.path().extension().is_some_and(|ext| ext == "json"))
        {
            let path = file.path();
            match File::open(&path)
                .map_err(anyhow::Error::from)
                .and_then(|file| Ok(serde_json::from_reader::<_, PendingSegment>(file)?))
            {
                Ok(pending) if pending.destination == destination => {
                    sessions
                        .entry(pending.session.id.clone())
                        .or_default()
                        .push(pending);
                }
                Ok(_) => {}
                Err(error) => log_error("读取上传队列", &path, &error),
            }
        }
        for mut pending in sessions.into_values() {
            pending.sort_by_key(|item| item.job.sequence);
            let session = pending[0].session.clone();
            let config = config.clone();
            let (sender, receiver) = mpsc::channel();
            let finished_at = pending.iter().map(|item| item.job.end_at).max().unwrap();
            let _ = sender.send(Message::Finish(finished_at));
            thread::spawn(move || run(config, session, receiver, pending));
        }
    }
}

impl Drop for Uploader {
    fn drop(&mut self) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(Message::Finish(Utc::now()));
        }
    }
}

fn log_error(stage: &str, path: &Path, error: &anyhow::Error) {
    // Reqwest errors can contain full request URLs. Keep configured addresses out of diagnostics.
    let detail = error
        .chain()
        .map(|cause| {
            if let Some(error) = cause.downcast_ref::<reqwest::Error>() {
                if error.is_timeout() {
                    return "请求超时".to_owned();
                }
                return error.status().map_or_else(
                    || "网络请求失败".to_owned(),
                    |status| format!("HTTP {status}"),
                );
            }
            cause.to_string()
        })
        .collect::<Vec<_>>()
        .join(": ");
    let filename = path.file_name().unwrap_or_default().to_string_lossy();
    let line = format!("{} {stage} {filename}: {detail}", Utc::now().to_rfc3339());
    eprintln!("{line}");
    if let Ok(mut log) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("stream-recorder-upload.log"))
    {
        let _ = writeln!(log, "{line}");
    }
}

#[derive(Serialize)]
struct SessionPayload<'a> {
    id: &'a str,
    #[serde(rename = "streamKey")]
    stream_key: &'a str,
    #[serde(rename = "startedAt")]
    started_at: String,
    #[serde(rename = "liveUrl")]
    live_url: &'a str,
}

#[derive(Serialize)]
struct SegmentPayload<'a> {
    id: String,
    sequence: u32,
    #[serde(rename = "startAt")]
    start_at: String,
    #[serde(rename = "endAt")]
    end_at: String,
    duration: f64,
    #[serde(rename = "directUrl")]
    direct_url: &'a str,
    size: u64,
}

fn run(
    config: Config,
    session: SessionInfo,
    receiver: Receiver<Message>,
    recovered: Vec<PendingSegment>,
) {
    let client = match Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            log_error("创建上传客户端", Path::new(&session.id), &error.into());
            return;
        }
    };
    let mut session_sent = false;
    let mut pending: VecDeque<_> = recovered
        .into_iter()
        .map(|item| (item, Instant::now(), 0_u32))
        .collect();
    let mut finished_at = None;
    loop {
        if let Some(ended_at) = finished_at.filter(|_| pending.is_empty()) {
            if session_sent {
                let result = finish_session(&client, &config, &session, ended_at);
                if let Err(error) = result {
                    log_error("结束录制会话", Path::new(&session.id), &error);
                }
            }
            return;
        }

        let now = Instant::now();
        let due = pending.iter().position(|(_, ready, _)| *ready <= now);
        let message = match finished_at {
            Some(_) => {
                if due.is_none() {
                    thread::sleep(Duration::from_millis(250));
                }
                None
            }
            None if due.is_some() => match receiver.try_recv() {
                Ok(message) => Some(message),
                Err(mpsc::TryRecvError::Disconnected) => Some(Message::Finish(Utc::now())),
                Err(mpsc::TryRecvError::Empty) => None,
            },
            None => match receiver.recv_timeout(Duration::from_millis(250)) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Disconnected) => Some(Message::Finish(Utc::now())),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
            },
        };
        match message {
            Some(Message::Segment(job)) => pending.push_back((job, Instant::now(), 0)),
            Some(Message::Finish(time)) => finished_at = Some(time),
            None => {}
        }
        let Some((mut item, _, attempts)) = due.and_then(|index| pending.remove(index)) else {
            continue;
        };
        match upload_segment(&client, &config, &mut item, &mut session_sent) {
            Ok(()) => {
                if let Some(directory) = &config.queue_dir {
                    if let Err(error) = fs::remove_file(item.checkpoint_path(directory)) {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            log_error("清理已登记的上传队列", &item.job.path, &error.into());
                        }
                    }
                }
            }
            Err(error) => {
                log_error("分片待重试", &item.job.path, &error);
                let delay = Duration::from_secs(5 * 2_u64.pow(attempts.min(3)));
                pending.push_back((item, Instant::now() + delay, attempts.saturating_add(1)));
            }
        }
    }
}

fn create_session(client: &Client, config: &Config, session: &SessionInfo) -> Result<()> {
    let endpoint = api_url(&config.vps, &format!("recorder/sessions"))?;
    client
        .post(endpoint)
        .bearer_auth(&config.token)
        .json(&SessionPayload {
            id: &session.id,
            stream_key: &session.stream_key,
            started_at: session.started_at.to_rfc3339(),
            live_url: &session.live_url,
        })
        .send()?
        .error_for_status()?;
    Ok(())
}

fn upload_segment(
    client: &Client,
    config: &Config,
    pending: &mut PendingSegment,
    session_sent: &mut bool,
) -> Result<()> {
    let job = &pending.job;
    let size = job.path.metadata().context("读取本地分片大小")?.len();
    let file_name = job
        .path
        .file_name()
        .context("分片没有文件名")?
        .to_string_lossy();
    let remote_path = format!("{}/{}", config.folder.trim_matches('/'), file_name);
    let directory = config.queue_dir.as_deref();

    if !matches!(pending.phase, Phase::Register(_)) {
        let link = find_direct_link(client, config, &remote_path, size).context("查询云盘直链")?;
        let direct_url = match link {
            Some(url) => url,
            None => {
                match pending.phase {
                    Phase::Uploaded => anyhow::bail!("云盘已接收分片，等待直链可用"),
                    Phase::PutUnconfirmed(at) if (Utc::now() - at).num_seconds() < 180 => {
                        anyhow::bail!("等待上一次云盘上传的结果")
                    }
                    _ => {}
                }
                let url = webdav_url(&config.webdav, &remote_path)?;
                let file = File::open(&job.path).context("打开本地分片")?;
                pending.phase = Phase::PutUnconfirmed(Utc::now());
                pending.checkpoint(directory);
                client
                    .put(url)
                    .basic_auth(&config.username, Some(&config.password))
                    .header(IF_NONE_MATCH, "*")
                    .timeout(Duration::from_secs(90))
                    .body(file)
                    .send()
                    .context("上传分片到云盘")?
                    .error_for_status()
                    .context("上传分片到云盘")?;
                pending.phase = Phase::Uploaded;
                pending.checkpoint(directory);
                find_direct_link(client, config, &remote_path, size)
                    .context("获取已上传分片的直链")?
                    .context("等待云盘直链可用")?
            }
        };
        pending.phase = Phase::Register(direct_url);
        pending.checkpoint(directory);
    }

    let Phase::Register(direct_url) = &pending.phase else {
        unreachable!()
    };
    if !*session_sent {
        create_session(client, config, &pending.session).context("向观看服务登记录制会话")?;
        *session_sent = true;
    }
    if let Err(error) = register_segment(client, config, &pending.session, job, size, direct_url) {
        if error
            .downcast_ref::<reqwest::Error>()
            .and_then(reqwest::Error::status)
            == Some(StatusCode::NOT_FOUND)
        {
            *session_sent = false;
        }
        return Err(error).context("向观看服务登记分片");
    }
    Ok(())
}

#[derive(Deserialize)]
struct DirectLink {
    url: String,
    size: Option<u64>,
}

fn find_direct_link(
    client: &Client,
    config: &Config,
    path: &str,
    expected_size: u64,
) -> Result<Option<String>> {
    let response = client
        .get(direct_link_url(&config.webdav, path)?)
        .basic_auth(&config.username, Some(&config.password))
        .send()?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let link: DirectLink = response.error_for_status()?.json()?;
    ensure!(
        link.size == Some(expected_size),
        "云盘同名文件的大小与本地分片不一致"
    );
    ensure!(!link.url.is_empty(), "云盘返回的直链为空");
    Ok(Some(link.url))
}

fn register_segment(
    client: &Client,
    config: &Config,
    session: &SessionInfo,
    job: &SegmentJob,
    size: u64,
    direct_url: &str,
) -> Result<()> {
    let endpoint = api_url(
        &config.vps,
        &format!("recorder/sessions/{}/segments", session.id),
    )?;
    client
        .post(endpoint)
        .bearer_auth(&config.token)
        .json(&SegmentPayload {
            id: format!("{}:{}", session.id, job.sequence),
            sequence: job.sequence,
            start_at: job.start_at.to_rfc3339(),
            end_at: job.end_at.to_rfc3339(),
            duration: (job.end_at - job.start_at).num_milliseconds() as f64 / 1000.0,
            direct_url,
            size,
        })
        .send()?
        .error_for_status()?;
    Ok(())
}

fn finish_session(
    client: &Client,
    config: &Config,
    session: &SessionInfo,
    ended_at: DateTime<Utc>,
) -> Result<()> {
    let endpoint = api_url(
        &config.vps,
        &format!("recorder/sessions/{}/finish", session.id),
    )?;
    client
        .post(endpoint)
        .bearer_auth(&config.token)
        .json(&serde_json::json!({ "endedAt": ended_at.to_rfc3339() }))
        .send()?
        .error_for_status()?;
    Ok(())
}

fn api_url(base: &str, path: &str) -> Result<Url> {
    let mut url = Url::parse(base.trim_end_matches('/'))?;
    let mut segments = vec!["api"];
    segments.extend(path.split('/'));
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("invalid VPS URL"))?
        .extend(segments);
    Ok(url)
}

fn webdav_url(base: &str, path: &str) -> Result<Url> {
    let mut url = Url::parse(base.trim_end_matches('/'))?;
    let segments: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("invalid WebDAV URL"))?
        .extend(segments);
    Ok(url)
}

fn direct_link_url(base: &str, path: &str) -> Result<Url> {
    let mut url = Url::parse(base.trim_end_matches('/'))?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("invalid WebDAV URL"))?
        .extend(["__seewopan", "api", "download-link"]);
    url.query_pairs_mut()
        .append_pair("path", &format!("/{}", path));
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpListener,
    };

    #[test]
    fn reuses_cloud_upload_and_retries_only_registration_after_restart() -> Result<()> {
        let responses = [
            ("GET /__seewopan/api/download-link", 404, "{}"),
            ("PUT /segments/clip.mp4", 504, "{}"),
            (
                "GET /__seewopan/api/download-link",
                200,
                r#"{"url":"https://example.test/clip.mp4","size":4}"#,
            ),
            ("POST /api/recorder/sessions", 201, "{}"),
            ("POST /api/recorder/sessions/test/segments", 503, "{}"),
            ("POST /api/recorder/sessions", 201, "{}"),
            ("POST /api/recorder/sessions/test/segments", 201, "{}"),
        ];
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let base = format!("http://{}", listener.local_addr()?);
        let server = thread::spawn(move || -> std::io::Result<()> {
            for (expected, code, body) in responses {
                let (mut socket, _) = listener.accept()?;
                socket.set_read_timeout(Some(Duration::from_secs(5)))?;
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                reader.read_line(&mut line)?;
                assert!(
                    line.starts_with(expected),
                    "{line:?} should start with {expected}"
                );
                let mut content_length = 0;
                loop {
                    line.clear();
                    if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        content_length = length.trim().parse().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; content_length])?;
                write!(
                    socket,
                    "HTTP/1.1 {code} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )?;
            }
            Ok(())
        });

        let directory = tempfile::tempdir()?;
        let path = directory.path().join("clip.mp4");
        fs::write(&path, "clip")?;
        let config = Config {
            webdav: base.clone(),
            folder: "segments".into(),
            vps: base,
            queue_dir: Some(directory.path().into()),
            ..Config::default()
        };
        let now = Utc::now();
        let mut pending = PendingSegment {
            session: SessionInfo {
                id: "test".into(),
                started_at: now,
                stream_key: "pgm".into(),
                live_url: String::new(),
            },
            destination: Destination::from(&config),
            job: SegmentJob {
                path,
                sequence: 0,
                start_at: now,
                end_at: now,
            },
            phase: Phase::Lookup,
        };
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .no_proxy()
            .build()?;
        let mut session_sent = false;
        assert!(upload_segment(&client, &config, &mut pending, &mut session_sent).is_err());
        assert!(matches!(pending.phase, Phase::PutUnconfirmed(_)));
        assert!(upload_segment(&client, &config, &mut pending, &mut session_sent).is_err());
        assert!(matches!(pending.phase, Phase::Register(_)));
        let saved = File::open(pending.checkpoint_path(directory.path()))?;
        let mut recovered = serde_json::from_reader(saved)?;
        upload_segment(&client, &config, &mut recovered, &mut false)?;
        server.join().unwrap()?;
        Ok(())
    }
}
