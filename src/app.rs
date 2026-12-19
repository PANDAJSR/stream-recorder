use crate::{media, srs};
use anyhow::{Context, Result};
use directories::{ProjectDirs, UserDirs};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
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
        }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        ProjectDirs::from("work", "PANDAJSR", "Stream Recorder")
            .map(|dirs| dirs.config_dir().join("recorder.json"))
    }

    fn load() -> Self {
        Self::path()
            .and_then(|path| fs::read(path).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        let Some(path) = Self::path() else {
            return Ok(());
        };
        fs::create_dir_all(path.parent().expect("settings directory"))?;
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

#[derive(Default)]
struct Overview {
    message: String,
    connected: bool,
    views: Views,
}

enum Command {
    Connect(Settings),
    Media(String, media::Command),
    Quit,
}

#[derive(Serialize)]
struct Snapshot {
    message: String,
    connected: bool,
    streams: Vec<media::Status>,
}

pub struct App {
    pub settings: Settings,
    state: Arc<Mutex<Overview>>,
    tx: mpsc::Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl Default for App {
    fn default() -> Self {
        let settings = Settings::load();
        let state = Arc::new(Mutex::new(Overview {
            message: "Enter the SRS addresses to discover streams.".into(),
            ..Overview::default()
        }));
        let (tx, rx) = mpsc::channel();
        let worker_state = state.clone();
        let worker = thread::spawn(move || {
            if let Err(error) = run(&worker_state, rx) {
                worker_state.lock().unwrap().message = format!("{error:#}");
            }
        });
        Self {
            settings,
            state,
            tx,
            worker: Some(worker),
        }
    }
}

impl App {
    pub fn connect(&mut self, settings: Settings) {
        self.settings = settings.clone();
        let _ = self.tx.send(Command::Connect(settings));
    }

    pub fn action(&self, id: String, action: media::Command) {
        let _ = self.tx.send(Command::Media(id, action));
    }

    pub fn snapshot(&self) -> String {
        let state = self.state.lock().unwrap();
        serde_json::to_string(&Snapshot {
            message: state.message.clone(),
            connected: state.connected,
            streams: state.views.values().map(|view| view.status()).collect(),
        })
        .unwrap_or_else(|_| "{}".into())
    }

    pub fn preview(&self, id: &str, after: i32) -> String {
        let view = self.state.lock().unwrap().views.get(id).cloned();
        view.map(|view| view.preview(after)).unwrap_or_default()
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

fn run(state: &Mutex<Overview>, rx: mpsc::Receiver<Command>) -> Result<()> {
    let client = Client::builder().timeout(Duration::from_secs(3)).build()?;
    let mut endpoint: Option<srs::Endpoint> = None;
    let mut folder = PathBuf::new();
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
            Ok(Command::Connect(settings)) => {
                if workers.values().any(|worker| worker.view.status().armed) {
                    state.lock().unwrap().message =
                        "Stop all recordings before changing servers.".into();
                    continue;
                }
                let validated = (|| -> Result<_> {
                    let endpoint = srs::Endpoint::new(&settings.api, &settings.playback)?;
                    let folder = PathBuf::from(settings.folder.trim());
                    anyhow::ensure!(folder.is_absolute(), "Choose an absolute recording folder");
                    fs::create_dir_all(&folder).context("Could not create the recording folder")?;
                    settings.save().context("Could not save settings")?;
                    Ok((endpoint, folder))
                })();
                match validated {
                    Ok((new_endpoint, new_folder)) => {
                        workers
                            .values()
                            .for_each(|worker| worker.send(media::Command::Quit));
                        workers.clear();
                        let mut overview = state.lock().unwrap();
                        overview.views.clear();
                        overview.message = "Connecting to SRS…".into();
                        overview.connected = false;
                        endpoint = Some(new_endpoint);
                        folder = new_folder;
                        next_poll = Instant::now();
                    }
                    Err(error) => {
                        state.lock().unwrap().message = format!("{error:#}");
                        continue;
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
        match discovery {
            Ok(streams) => {
                let mut state = state.lock().unwrap();
                for (id, worker) in &workers {
                    if !streams.iter().any(|stream| &stream.id == id) {
                        worker.online(None);
                    }
                }
                for stream in &streams {
                    let worker = workers.entry(stream.id.clone()).or_insert_with(|| {
                        let worker = media::Worker::new(stream, folder.clone());
                        state.views.insert(stream.id.clone(), worker.view.clone());
                        worker
                    });
                    worker.online(Some(stream.clone()));
                }
                if !state.connected || !state.message.starts_with("Connected") {
                    state.message = "Connected to SRS".into();
                }
                state.connected = true;
            }
            Err(error) => {
                let mut state = state.lock().unwrap();
                state.message = format!("{error:#}");
                state.connected = false;
            }
        }
    }
    workers
        .values()
        .for_each(|worker| worker.send(media::Command::Quit));
    Ok(())
}
