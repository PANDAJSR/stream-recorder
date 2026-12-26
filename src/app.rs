use crate::{media, srs, upload};
use anyhow::{ensure, Context, Result};
use directories::{ProjectDirs, UserDirs};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type Views = BTreeMap<String, Arc<media::View>>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub api: String,
    pub playback: String,
    pub folder: String,
    pub columns: u8,
    pub segment_seconds: u32,
    pub webdav: String,
    pub webdav_user: String,
    pub webdav_password: String,
    pub webdav_folder: String,
    pub vps: String,
    pub vps_token: String,
    pub stream_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        let folder = UserDirs::new()
            .and_then(|dirs| dirs.video_dir().map(Path::to_path_buf))
            .unwrap_or_else(std::env::temp_dir)
            .join("Stream Recorder");
        Self {
            api: String::new(),
            playback: String::new(),
            folder: folder.to_string_lossy().into_owned(),
            columns: 2,
            segment_seconds: 15,
            webdav: String::new(),
            webdav_user: String::new(),
            webdav_password: String::new(),
            webdav_folder: "carnival/segments".into(),
            vps: String::new(),
            vps_token: String::new(),
            stream_key: "pgm".into(),
        }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        ProjectDirs::from("work", "PANDAJSR", "Stream Recorder")
            .map(|dirs| dirs.config_dir().join("recorder.json"))
    }

    fn load(path: Option<&Path>) -> Self {
        let mut settings: Self = path
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        settings.columns = settings.columns.clamp(1, 4);
        settings.segment_seconds = settings.segment_seconds.clamp(10, 30);
        settings
    }

    pub fn ensure_folder(&self) -> Result<&Path> {
        let folder = Path::new(&self.folder);
        ensure!(folder.is_absolute(), "请输入录制目录的绝对路径");
        fs::create_dir_all(folder).context("无法创建录制目录")?;
        Ok(folder)
    }

    fn check_folder(&self) -> Result<()> {
        tempfile::NamedTempFile::new_in(self.ensure_folder()?).context("无法写入录制目录")?;
        Ok(())
    }

    fn save(&self, path: Option<&Path>) -> Result<()> {
        let Some(path) = path else { return Ok(()) };
        let parent = path.parent().context("找不到设置目录")?;
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.persist(path)?;
        Ok(())
    }

    fn endpoint(&self) -> Result<Option<srs::Endpoint>> {
        if self.api.is_empty() && self.playback.is_empty() {
            return Ok(None);
        }
        srs::Endpoint::new(&self.api, &self.playback)
            .map(Some)
            .context("请检查 SRS API 和 HTTP-FLV 地址")
    }

    fn normalize(&mut self) {
        self.api = self.api.trim().to_owned();
        self.playback = self.playback.trim().to_owned();
        self.folder = self.folder.trim().to_owned();
        self.webdav = self.webdav.trim().trim_end_matches('/').to_owned();
        self.webdav_user = self.webdav_user.trim().to_owned();
        self.webdav_folder = self.webdav_folder.trim_matches('/').to_owned();
        self.vps = self.vps.trim().trim_end_matches('/').to_owned();
        self.vps_token = self.vps_token.trim().to_owned();
        self.stream_key = self.stream_key.trim().to_owned();
        self.columns = self.columns.clamp(1, 4);
        self.segment_seconds = self.segment_seconds.clamp(10, 30);
    }

    fn upload_config(&self, config_path: Option<&Path>) -> upload::Config {
        upload::Config {
            webdav: self.webdav.clone(),
            username: self.webdav_user.clone(),
            password: self.webdav_password.clone(),
            folder: self.webdav_folder.clone(),
            vps: self.vps.clone(),
            token: self.vps_token.clone(),
            stream_key: self.stream_key.clone(),
            queue_dir: config_path
                .and_then(Path::parent)
                .map(|path| path.join("pending-uploads")),
        }
    }
}

#[derive(Clone, Serialize)]
struct ApplyResult {
    request: i32,
    error: Option<String>,
}

struct Overview {
    message: String,
    connected: bool,
    views: Views,
    settings: Settings,
    options_result: Option<ApplyResult>,
}

enum Command {
    Apply(i32, Settings),
    Media(String, media::Command),
    Quit,
}

#[derive(Serialize)]
struct Snapshot<'a> {
    message: &'a str,
    connected: bool,
    streams: Vec<media::Status>,
    columns: u8,
    options_result: &'a Option<ApplyResult>,
}

pub struct App {
    state: Arc<Mutex<Overview>>,
    tx: mpsc::Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

pub struct PreviewSource {
    state: Arc<Mutex<Overview>>,
}

impl PreviewSource {
    pub fn buffer(&self, slot: u32) -> Option<gst::Buffer> {
        let view = self
            .state
            .lock()
            .unwrap()
            .views
            .values()
            .find(|view| view.preview_slot == slot)
            .cloned();
        view.and_then(|view| view.preview_frame())
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new(Settings::path())
    }
}

impl App {
    fn new(path: Option<PathBuf>) -> Self {
        let settings = Settings::load(path.as_deref());
        let state = Arc::new(Mutex::new(Overview {
            message: String::new(),
            connected: false,
            views: Views::new(),
            settings,
            options_result: None,
        }));
        let (tx, rx) = mpsc::channel();
        let worker_state = state.clone();
        let worker = thread::spawn(move || {
            if let Err(error) = run(&worker_state, rx, path.as_deref()) {
                worker_state.lock().unwrap().message = format!("{error:#}");
            }
        });
        Self {
            state,
            tx,
            worker: Some(worker),
        }
    }

    pub fn settings(&self) -> Settings {
        self.state.lock().unwrap().settings.clone()
    }

    pub fn apply(&self, request: i32, settings: Settings) {
        if self.tx.send(Command::Apply(request, settings)).is_err() {
            self.state.lock().unwrap().options_result = Some(ApplyResult {
                request,
                error: Some("设置服务已停止，请重新打开应用。".into()),
            });
        }
    }

    pub fn action(&self, id: String, action: media::Command) {
        let _ = self.tx.send(Command::Media(id, action));
    }

    pub fn snapshot(&self) -> String {
        let state = self.state.lock().unwrap();
        serde_json::to_string(&Snapshot {
            message: &state.message,
            connected: state.connected,
            streams: state.views.values().map(|view| view.status()).collect(),
            columns: state.settings.columns,
            options_result: &state.options_result,
        })
        .unwrap_or_else(|_| "{}".into())
    }

    pub fn preview_token(&self, id: &str, after: i32) -> Option<(u32, i32)> {
        let view = self.state.lock().unwrap().views.get(id).cloned();
        view.and_then(|view| view.preview_token(after))
    }

    pub fn preview_source(&self) -> PreviewSource {
        PreviewSource {
            state: self.state.clone(),
        }
    }

    pub fn close(&mut self) {
        let _ = self.tx.send(Command::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(state: &Mutex<Overview>, rx: mpsc::Receiver<Command>, config: Option<&Path>) -> Result<()> {
    let client = Client::builder().timeout(Duration::from_secs(3)).build()?;
    let mut settings = state.lock().unwrap().settings.clone();
    upload::Uploader::resume(settings.upload_config(config));
    let mut endpoint = match settings.endpoint() {
        Ok(endpoint) => endpoint,
        Err(error) => {
            state.lock().unwrap().message = format!("{error:#}");
            None
        }
    };
    let folder = Arc::new(Mutex::new(PathBuf::from(&settings.folder)));
    let mut workers: BTreeMap<String, media::Worker> = BTreeMap::new();
    let mut next_poll = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Command::Media(id, command)) => {
                if let Some(worker) = workers.get(&id) {
                    worker.send(command);
                }
            }
            Ok(Command::Apply(request, mut pending)) => {
                pending.normalize();
                let worker_config_changed = pending.api != settings.api
                    || pending.playback != settings.playback
                    || pending.segment_seconds != settings.segment_seconds
                    || pending.webdav != settings.webdav
                    || pending.webdav_user != settings.webdav_user
                    || pending.webdav_password != settings.webdav_password
                    || pending.webdav_folder != settings.webdav_folder
                    || pending.vps != settings.vps
                    || pending.vps_token != settings.vps_token
                    || pending.stream_key != settings.stream_key;
                let validated = (|| -> Result<_> {
                    let endpoint = pending.endpoint()?;
                    if worker_config_changed {
                        ensure!(
                            workers.values().all(|worker| !worker.view.status().armed),
                            "请先停止录制，再更换 SRS 地址"
                        );
                    }
                    if pending.folder != settings.folder {
                        pending.check_folder()?;
                    }
                    pending.save(config).context("无法保存选项")?;
                    Ok(endpoint)
                })();
                match validated {
                    Ok(new_endpoint) => {
                        *folder.lock().unwrap() = PathBuf::from(&pending.folder);
                        if worker_config_changed {
                            workers
                                .values()
                                .for_each(|worker| worker.send(media::Command::Quit));
                            workers.clear();
                            endpoint = new_endpoint;
                            next_poll = Instant::now();
                        }
                        settings = pending;
                        let mut overview = state.lock().unwrap();
                        if worker_config_changed {
                            overview.views.clear();
                            overview.message = if endpoint.is_some() {
                                "正在连接 SRS…".into()
                            } else {
                                String::new()
                            };
                            overview.connected = false;
                        }
                        overview.settings = settings.clone();
                        overview.options_result = Some(ApplyResult {
                            request,
                            error: None,
                        });
                    }
                    Err(error) => {
                        state.lock().unwrap().options_result = Some(ApplyResult {
                            request,
                            error: Some(format!("{error:#}")),
                        });
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        let Some(endpoint) = &endpoint else { continue };
        if Instant::now() < next_poll {
            continue;
        }
        let discovery = endpoint.discover(&client);
        next_poll = Instant::now() + Duration::from_secs(2);
        let mut state = state.lock().unwrap();
        match discovery {
            Ok(streams) => {
                for (id, worker) in &workers {
                    if !streams.iter().any(|stream| &stream.id == id) {
                        worker.online(None);
                    }
                }
                for stream in &streams {
                    let worker = workers.entry(stream.id.clone()).or_insert_with(|| {
                        let worker = media::Worker::new(
                            stream,
                            folder.clone(),
                            settings.segment_seconds,
                            settings.upload_config(config),
                        );
                        state.views.insert(stream.id.clone(), worker.view.clone());
                        worker
                    });
                    worker.online(Some(stream.clone()));
                }
                state.message = "已连接 SRS".into();
                state.connected = true;
            }
            Err(error) => {
                state.message = format!("SRS 连接失败 · {error:#}");
                state.connected = false;
            }
        }
    }
    workers
        .values()
        .for_each(|worker| worker.send(media::Command::Quit));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_folder_and_layout_without_an_srs_connection() -> Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("recorder.json");
        let folder = root.path().join("录制 % 01");
        let app = App::new(Some(file.clone()));
        let mut settings = app.settings();
        settings.folder = folder.to_string_lossy().into_owned();
        settings.columns = 4;
        app.apply(1, settings);
        let deadline = Instant::now() + Duration::from_secs(3);
        let error = loop {
            if let Some(result) = app.state.lock().unwrap().options_result.clone() {
                assert_eq!(result.request, 1);
                break result.error;
            }
            assert!(Instant::now() < deadline, "options did not complete");
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(error, None);
        assert!(folder.is_dir());
        let restored = Settings::load(Some(&file));
        assert_eq!(restored.folder, folder.to_string_lossy());
        assert_eq!(restored.columns, 4);
        Ok(())
    }
}
