use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use reqwest::blocking::Client;
use serde::Serialize;
use std::{
    collections::VecDeque,
    fs::File,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::Duration,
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
}

impl Config {
    pub fn enabled(&self) -> bool {
        !self.webdav.is_empty() && !self.vps.is_empty()
    }
}

#[derive(Clone)]
pub struct SessionInfo {
    pub id: String,
    pub started_at: DateTime<Utc>,
    pub stream_key: String,
    pub live_url: String,
}

#[derive(Clone)]
pub struct SegmentJob {
    pub path: PathBuf,
    pub sequence: u32,
    pub start_at: DateTime<Utc>,
    pub end_at: DateTime<Utc>,
}

enum Message {
    Segment(SegmentJob),
    Finish,
}

pub struct Uploader {
    tx: Option<Sender<Message>>,
    thread: Option<JoinHandle<()>>,
}

impl Uploader {
    pub fn disabled() -> Self {
        Self {
            tx: None,
            thread: None,
        }
    }

    pub fn new(config: Config, session: SessionInfo) -> Self {
        if !config.enabled() {
            return Self::disabled();
        }
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || run(config, session, rx));
        Self {
            tx: Some(tx),
            thread: Some(thread),
        }
    }

    pub fn submit(&self, job: SegmentJob) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Message::Segment(job));
        }
    }
}

impl Drop for Uploader {
    fn drop(&mut self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Message::Finish);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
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

fn run(config: Config, session: SessionInfo, rx: Receiver<Message>) {
    let client = match Client::builder().timeout(Duration::from_secs(90)).build() {
        Ok(client) => client,
        Err(_) => return,
    };
    let mut session_sent = false;
    let mut pending = VecDeque::new();
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(Message::Finish) => {
                if session_sent {
                    let _ = retry(|| finish_session(&client, &config, &session));
                }
                break;
            }
            Ok(Message::Segment(job)) => pending.push_back(job),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let Some(job) = pending.pop_front() else {
            continue;
        };
        if !session_sent {
            session_sent = retry(|| create_session(&client, &config, &session));
        }
        if !session_sent || !retry(|| upload_segment(&client, &config, &session, job.clone())) {
            pending.push_back(job);
            eprintln!(
                "upload failed, will retry: {}",
                pending.back().map(|item| item.path.display()).unwrap()
            );
        }
    }
}

fn retry<F>(mut action: F) -> bool
where
    F: FnMut() -> Result<()>,
{
    for attempt in 0..3 {
        match action() {
            Ok(()) => return true,
            Err(_) if attempt < 2 => thread::sleep(Duration::from_secs(2_u64.pow(attempt + 1))),
            Err(_) => return false,
        }
    }
    false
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
    session: &SessionInfo,
    job: SegmentJob,
) -> Result<()> {
    let file_name = job
        .path
        .file_name()
        .context("segment has no file name")?
        .to_string_lossy();
    let remote_path = format!("{}/{}", config.folder.trim_matches('/'), file_name);
    let put_url = webdav_url(&config.webdav, &remote_path)?;
    let file =
        File::open(&job.path).with_context(|| format!("could not open {}", job.path.display()))?;
    client
        .put(put_url)
        .basic_auth(&config.username, Some(&config.password))
        .body(file)
        .send()?
        .error_for_status()?;

    let link_url = direct_link_url(&config.webdav, &remote_path)?;
    let direct_url = client
        .get(link_url)
        .basic_auth(&config.username, Some(&config.password))
        .send()?
        .error_for_status()?
        .json::<serde_json::Value>()?
        .get("url")
        .and_then(serde_json::Value::as_str)
        .context("direct-link API did not return url")?
        .to_owned();

    let size = job.path.metadata()?.len();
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
            direct_url: &direct_url,
            size,
        })
        .send()?
        .error_for_status()?;
    Ok(())
}

fn finish_session(client: &Client, config: &Config, session: &SessionInfo) -> Result<()> {
    let endpoint = api_url(
        &config.vps,
        &format!("recorder/sessions/{}/finish", session.id),
    )?;
    client
        .post(endpoint)
        .bearer_auth(&config.token)
        .json(&serde_json::json!({ "endedAt": Utc::now().to_rfc3339() }))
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
