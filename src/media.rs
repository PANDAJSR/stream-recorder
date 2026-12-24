use crate::{srs::Stream, upload};
use anyhow::{anyhow, ensure, Context, Result};
use chrono::{DateTime, Utc};
use gst::prelude::*;
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(15);
const RECONNECT: Duration = Duration::from_secs(1);
const VIDEO_TIMEOUT: Duration = Duration::from_secs(8);
pub const PREVIEW_WIDTH: i32 = 1280;
pub const PREVIEW_HEIGHT: i32 = 720;
static NEXT_PREVIEW_SLOT: AtomicU32 = AtomicU32::new(1);

const INPUT: &str = "
    souphttpsrc name=network timeout=7 retries=0 ! flvdemux name=demux
    demux.video ! queue ! h264parse config-interval=-1 !
        video/x-h264,stream-format=avc,alignment=au ! tee name=video
    video. ! queue ! appsink name=video_encoded sync=false async=false
    video. ! queue name=preview_input leaky=downstream max-size-buffers=12 max-size-bytes=0 max-size-time=0 !
        decodebin ! videorate max-rate=30 ! videoscale add-borders=true ! videoconvert !
        video/x-raw,format=RGBA,width=1280,height=720,pixel-aspect-ratio=1/1 !
        appsink name=preview sync=false async=false max-buffers=1 drop=true
    demux.audio ! queue ! aacparse ! audio/mpeg,mpegversion=4,stream-format=raw !
        appsink name=audio_encoded sync=false async=false
";

pub enum Command {
    Start,
    Stop,
    Split,
    SetPreview(bool),
    Quit,
}

#[derive(Clone, Serialize)]
pub struct Status {
    pub id: String,
    pub label: String,
    pub online: bool,
    pub armed: bool,
    pub recording: bool,
    pub splitting: bool,
    pub seconds: u64,
    pub message: String,
    pub last_file: String,
    pub preview_enabled: bool,
}

struct Preview {
    enabled: bool,
    needs_keyframe: bool,
    first_pts: Option<gst::ClockTime>,
    generation: i32,
    frame: Option<gst::Buffer>,
}

impl Preview {
    fn clear(&mut self) {
        self.frame = None;
        self.needs_keyframe = true;
        self.first_pts = None;
    }
}

pub struct View {
    status: Mutex<Status>,
    pub preview_slot: u32,
    preview: Mutex<Preview>,
}

impl View {
    fn new(id: String, label: String) -> Self {
        Self {
            status: Mutex::new(Status {
                id,
                label,
                online: true,
                armed: false,
                recording: false,
                splitting: false,
                seconds: 0,
                message: "Connecting…".into(),
                last_file: String::new(),
                preview_enabled: true,
            }),
            preview_slot: NEXT_PREVIEW_SLOT.fetch_add(1, Ordering::Relaxed),
            preview: Mutex::new(Preview {
                enabled: true,
                needs_keyframe: true,
                first_pts: None,
                generation: 0,
                frame: None,
            }),
        }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    pub fn preview_token(&self, after: i32) -> Option<(u32, i32)> {
        let preview = self.preview.lock().unwrap();
        (preview.generation != after && preview.frame.is_some())
            .then_some((self.preview_slot, preview.generation))
    }

    pub fn preview_frame(&self) -> Option<gst::Buffer> {
        self.preview.lock().unwrap().frame.clone()
    }

    fn set_preview(&self, enabled: bool) {
        let mut preview = self.preview.lock().unwrap();
        if preview.enabled != enabled {
            preview.enabled = enabled;
            preview.clear();
        }
    }

    fn clear_preview(&self) {
        self.preview.lock().unwrap().clear();
    }

    fn pass_preview_packet(&self, buffer: &gst::BufferRef) -> bool {
        let mut preview = self.preview.lock().unwrap();
        if !preview.enabled {
            return false;
        }
        if preview.needs_keyframe {
            if buffer.flags().contains(gst::BufferFlags::DELTA_UNIT) {
                return false;
            }
            preview.needs_keyframe = false;
            preview.first_pts = buffer.pts();
        }
        true
    }

    fn store_preview_frame(&self, buffer: &gst::BufferRef) {
        let mut preview = self.preview.lock().unwrap();
        if preview.enabled
            && !preview.needs_keyframe
            && !buffer
                .pts()
                .zip(preview.first_pts)
                .is_some_and(|(pts, first)| pts < first)
        {
            preview.generation = preview.generation.wrapping_add(1);
            preview.frame = Some(buffer.to_owned());
        }
    }
}

pub struct Worker {
    pub view: Arc<View>,
    online: Arc<Mutex<Option<Stream>>>,
    commands: mpsc::Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn new(
        stream: &Stream,
        folder: Arc<Mutex<PathBuf>>,
        segment_seconds: u32,
        mut upload_config: upload::Config,
    ) -> Self {
        upload_config.stream_key = stream.label.clone();
        let (commands, queue) = mpsc::channel();
        let view = Arc::new(View::new(stream.id.clone(), stream.label.clone()));
        let online = Arc::new(Mutex::new(Some(stream.clone())));
        let stream_view = Arc::clone(&view);
        let stream_online = Arc::clone(&online);
        let thread = thread::spawn(move || {
            Session::new(folder, stream_view, segment_seconds, upload_config)
                .run(&stream_online, queue);
        });
        Self {
            view,
            online,
            commands,
            thread: Some(thread),
        }
    }

    pub fn online(&self, stream: Option<Stream>) {
        *self.online.lock().unwrap() = stream;
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Video,
    Audio,
}

struct Packet {
    kind: Kind,
    sample: gst::Sample,
}

struct Input {
    pipeline: gst::Pipeline,
    bus: gst::Bus,
    packets: mpsc::Receiver<Packet>,
    overflow: Arc<AtomicBool>,
}

impl Input {
    fn new(url: &str, view: &Arc<View>) -> Result<Self> {
        let pipeline = gst::parse::launch(INPUT)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| anyhow!("Invalid input pipeline"))?;
        pipeline
            .by_name("network")
            .context("HTTP source is missing")?
            .set_property("location", url);
        let (tx, packets) = mpsc::sync_channel(240);
        let overflow = Arc::new(AtomicBool::new(false));
        for (name, kind) in [
            ("video_encoded", Kind::Video),
            ("audio_encoded", Kind::Audio),
        ] {
            let tx = tx.clone();
            let overflow = Arc::clone(&overflow);
            sink(&pipeline, name)?.set_callbacks(
                gst_app::AppSinkCallbacks::builder()
                    .new_sample(move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        if matches!(
                            tx.try_send(Packet { kind, sample }),
                            Err(mpsc::TrySendError::Full(_))
                        ) {
                            overflow.store(true, Ordering::Relaxed);
                        }
                        Ok(gst::FlowSuccess::Ok)
                    })
                    .build(),
            );
        }
        let gate_view = Arc::clone(view);
        pipeline
            .by_name("preview_input")
            .and_then(|queue| queue.static_pad("src"))
            .context("Preview gate is missing")?
            .add_probe(gst::PadProbeType::BUFFER, move |_, probe| {
                match probe.buffer() {
                    Some(buffer) if !gate_view.pass_preview_packet(buffer) => {
                        gst::PadProbeReturn::Drop
                    }
                    _ => gst::PadProbeReturn::Ok,
                }
            })
            .context("Could not install the preview gate")?;
        let view = Arc::clone(view);
        sink(&pipeline, "preview")?.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    view.store_preview_frame(buffer);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let bus = pipeline.bus().context("No input bus")?;
        let input = Self {
            pipeline,
            bus,
            packets,
            overflow,
        };
        input.pipeline.set_state(gst::State::Playing)?;
        Ok(input)
    }

    fn check(&self) -> Result<()> {
        ensure!(
            !self.overflow.swap(false, Ordering::Relaxed),
            "Input queue overflow"
        );
        while let Some(message) = self.bus.pop() {
            match message.view() {
                gst::MessageView::Error(error) => anyhow::bail!("{}", error.error()),
                gst::MessageView::Eos(_) => anyhow::bail!("SRS ended the stream"),
                _ => {}
            }
        }
        Ok(())
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

fn sink(pipeline: &gst::Pipeline, name: &str) -> Result<gst_app::AppSink> {
    pipeline
        .by_name(name)
        .and_then(|element| element.downcast().ok())
        .with_context(|| format!("Missing GStreamer appsink {name}"))
}

pub fn check_plugins() -> Result<()> {
    for name in [
        "souphttpsrc",
        "flvdemux",
        "h264parse",
        "aacparse",
        "decodebin",
        "videoconvert",
        "videoscale",
        "videorate",
        "appsink",
        "appsrc",
        "splitmuxsink",
        "mp4mux",
    ] {
        ensure!(
            gst::ElementFactory::find(name).is_some(),
            "GStreamer element {name} was not found"
        );
    }
    Ok(())
}

struct Session {
    folder: Arc<Mutex<PathBuf>>,
    view: Arc<View>,
    input: Option<Input>,
    current: Option<String>,
    audio_caps: Option<gst::Caps>,
    recorder: Option<Recorder>,
    retry: Instant,
    last_video: Instant,
    armed: bool,
    error: Option<String>,
    segment_seconds: u32,
    upload_config: upload::Config,
    live_url: String,
}

impl Session {
    fn new(
        folder: Arc<Mutex<PathBuf>>,
        view: Arc<View>,
        segment_seconds: u32,
        upload_config: upload::Config,
    ) -> Self {
        Self {
            folder,
            view,
            input: None,
            current: None,
            audio_caps: None,
            recorder: None,
            retry: Instant::now(),
            last_video: Instant::now(),
            armed: false,
            error: None,
            segment_seconds: segment_seconds.clamp(10, 30),
            upload_config,
            live_url: String::new(),
        }
    }

    fn run(mut self, live: &Mutex<Option<Stream>>, commands: mpsc::Receiver<Command>) {
        loop {
            match commands.recv_timeout(POLL) {
                Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(Command::Start) => {
                    self.armed = true;
                    self.error = None;
                }
                Ok(Command::Stop) => {
                    self.armed = false;
                    self.close_recording();
                }
                Ok(Command::Split) => {
                    if let Some(recorder) = &mut self.recorder {
                        recorder.split();
                    }
                }
                Ok(Command::SetPreview(enabled)) => self.view.set_preview(enabled),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let published = live.lock().unwrap().clone();
            self.update(published.as_ref());
        }
        self.close_recording();
    }

    fn update(&mut self, published: Option<&Stream>) {
        let publication = published.map(|stream| &stream.session);
        if publication != self.current.as_ref() {
            self.disconnect();
            self.current = publication.cloned();
            self.retry = Instant::now();
        }

        if let Some(stream) = published {
            self.live_url = stream.url.to_string();
            if self.input.is_none() && Instant::now() >= self.retry {
                match Input::new(stream.url.as_str(), &self.view) {
                    Ok(input) => {
                        self.input = Some(input);
                        self.last_video = Instant::now();
                        self.error = None;
                    }
                    Err(error) => {
                        self.error = Some(format!("{error:#}"));
                        self.retry = Instant::now() + RECONNECT;
                    }
                }
            }
        }

        let mut packets = Vec::new();
        let input_health = self.input.as_ref().map(|input| {
            packets.extend(input.packets.try_iter().take(240));
            input.check()
        });

        for packet in packets {
            if let Err(error) = self.packet(packet) {
                self.recording_failed(error);
            }
        }

        if let Some(health) = input_health {
            if let Err(error) = health {
                self.connection_failed(error.to_string());
            } else if self.last_video.elapsed() > VIDEO_TIMEOUT {
                self.connection_failed("No H.264 video received for 8 seconds".into());
            }
        }

        let mux_health = self.recorder.as_mut().map(Recorder::poll);
        if let Some(Err(error)) = mux_health {
            self.recording_failed(error);
        }
        if self.recorder.as_ref().is_some_and(|recorder| {
            recorder.segment_started.elapsed().as_secs() >= self.segment_seconds as u64
        }) {
            if let Some(recorder) = &mut self.recorder {
                recorder.split();
            }
        }
        self.update_view(published.is_some());
    }

    fn packet(&mut self, packet: Packet) -> Result<()> {
        let buffer = packet.sample.buffer().context("Media packet has no data")?;
        if matches!(packet.kind, Kind::Audio) {
            self.audio_caps = packet.sample.caps().map(ToOwned::to_owned);
        } else {
            self.last_video = Instant::now();
            let keyframe = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
            if keyframe && self.armed && self.recorder.is_none() {
                let caps = packet.sample.caps().context("Video caps missing")?;
                let base = buffer
                    .dts()
                    .or(buffer.pts())
                    .context("Video timestamp missing")?;
                self.recorder = Some(Recorder::new(
                    self.folder.clone(),
                    self.view.clone(),
                    caps,
                    self.audio_caps.as_deref(),
                    base,
                    self.upload_config.clone(),
                    &self.live_url,
                )?);
            }
        }
        if let Some(recorder) = &self.recorder {
            recorder.push(packet.kind, buffer)?;
        }
        Ok(())
    }

    fn disconnect(&mut self) {
        self.close_recording();
        self.input = None;
        self.audio_caps = None;
        self.view.clear_preview();
    }

    fn connection_failed(&mut self, error: String) {
        self.disconnect();
        self.error = Some(error);
        self.retry = Instant::now() + RECONNECT;
    }

    fn recording_failed(&mut self, error: anyhow::Error) {
        self.armed = false;
        self.close_recording();
        self.error = Some(format!("Recording failed: {error:#}"));
    }

    fn close_recording(&mut self) {
        if let Some(mut recorder) = self.recorder.take() {
            if let Err(error) = recorder.finish() {
                self.error = Some(format!("Could not finalize segment: {error:#}"));
            }
        }
    }

    fn update_view(&self, published: bool) {
        let mut status = self.view.status.lock().unwrap();
        status.online = published;
        let preview = self.view.preview.lock().unwrap();
        status.preview_enabled = preview.enabled;
        status.armed = self.armed;
        status.recording = self.recorder.is_some();
        status.splitting = self
            .recorder
            .as_ref()
            .is_some_and(|recorder| recorder.splitting);
        status.seconds = self
            .recorder
            .as_ref()
            .map_or(0, |r| r.started.elapsed().as_secs());
        status.message = if let Some(error) = &self.error {
            error.clone()
        } else if status.splitting {
            "Splitting at a keyframe…".into()
        } else if status.recording {
            "Recording".into()
        } else if self.armed && published {
            "Waiting for a keyframe…".into()
        } else if self.armed {
            "Offline · will resume recording".into()
        } else if !published {
            "Offline".into()
        } else if preview.enabled && preview.frame.is_none() {
            "Waiting for video…".into()
        } else {
            "Live".into()
        };
    }
}

struct ClosedSegment {
    source: PathBuf,
    since: Instant,
    sequence: u32,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
}

struct Recorder {
    pipeline: gst::Pipeline,
    mux: gst::Element,
    bus: gst::Bus,
    video: gst_app::AppSrc,
    audio: Option<gst_app::AppSrc>,
    base: gst::ClockTime,
    view: Arc<View>,
    started: Instant,
    segment_started: Instant,
    segment_started_at: DateTime<Utc>,
    next_sequence: u32,
    splitting: bool,
    closed_segments: Vec<ClosedSegment>,
    uploader: upload::Uploader,
}

impl Recorder {
    fn new(
        folder: Arc<Mutex<PathBuf>>,
        view: Arc<View>,
        video_caps: &gst::CapsRef,
        audio_caps: Option<&gst::CapsRef>,
        base: gst::ClockTime,
        upload_config: upload::Config,
        live_url: &str,
    ) -> Result<Self> {
        let label = view.status().label;
        let name: String = label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(64)
            .collect();
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%9f");
        let prefix = format!("{name}-{stamp}");
        let initial_folder = folder.lock().unwrap().clone();
        fs::create_dir_all(&initial_folder).context("Could not create the recording folder")?;
        let template = initial_folder
            .join(&prefix)
            .to_string_lossy()
            .replace('%', "%%");
        let file_prefix = prefix.clone();
        let pipeline = gst::Pipeline::new();
        let mux = gst::ElementFactory::make("splitmuxsink")
            .property("async-finalize", true)
            .property("muxer-factory", "mp4mux")
            .property("location", format!("{template}-%05d.mp4.part"))
            .build()?;
        mux.connect("format-location", false, move |values| {
            let segment = values.get(1)?.get::<u32>().ok()?;
            let path = folder
                .lock()
                .unwrap()
                .join(format!("{file_prefix}-{segment:05}.mp4.part"));
            Some(path.to_string_lossy().as_ref().to_value())
        });
        pipeline.add(&mux)?;

        let video = Self::source(&pipeline, &mux, "video", video_caps)?;
        let audio = audio_caps
            .map(|caps| Self::source(&pipeline, &mux, "audio_%u", caps))
            .transpose()?;
        let bus = pipeline.bus().context("No recording bus")?;
        let started_at = Utc::now();
        let session_id = format!("{}-{}", prefix, started_at.timestamp_millis());
        let stream_key = upload_config.stream_key.clone();
        let uploader = upload::Uploader::new(
            upload_config,
            upload::SessionInfo {
                id: session_id,
                started_at,
                stream_key,
                live_url: live_url.to_owned(),
            },
        );
        let recorder = Self {
            pipeline,
            mux,
            bus,
            video,
            audio,
            base,
            view,
            started: Instant::now(),
            segment_started: Instant::now(),
            segment_started_at: started_at,
            next_sequence: 0,
            splitting: false,
            closed_segments: Vec::new(),
            uploader,
        };
        recorder.pipeline.set_state(gst::State::Playing)?;
        Ok(recorder)
    }

    fn source(
        pipeline: &gst::Pipeline,
        mux: &gst::Element,
        pad: &str,
        caps: &gst::CapsRef,
    ) -> Result<gst_app::AppSrc> {
        let caps = caps.to_owned();
        let source = gst_app::AppSrc::builder()
            .format(gst::Format::Time)
            .caps(&caps)
            .build();
        pipeline.add(&source)?;
        let target = mux
            .request_pad_simple(pad)
            .with_context(|| format!("Missing {pad} mux pad"))?;
        source
            .static_pad("src")
            .context("Missing appsrc pad")?
            .link(&target)?;
        Ok(source)
    }

    fn push(&self, kind: Kind, buffer: &gst::BufferRef) -> Result<()> {
        let source = match kind {
            Kind::Video => &self.video,
            Kind::Audio => match &self.audio {
                Some(source) => source,
                None => return Ok(()),
            },
        };
        ensure!(
            source.current_level_bytes() < 32 * 1024 * 1024,
            "Disk writer queue is full"
        );
        if buffer
            .dts()
            .or(buffer.pts())
            .is_some_and(|time| time < self.base)
        {
            return Ok(());
        }
        let mut packet = buffer.copy();
        let copy = packet.get_mut().context("Could not copy media buffer")?;
        copy.set_pts(buffer.pts().map(|time| time.saturating_sub(self.base)));
        copy.set_dts(buffer.dts().map(|time| time.saturating_sub(self.base)));
        source.push_buffer(packet)?;
        Ok(())
    }

    fn split(&mut self) {
        if !self.splitting {
            self.splitting = true;
            self.mux.emit_by_name::<()>("split-after", &[]);
        }
    }

    fn consume(&mut self, message: &gst::Message) -> Result<bool> {
        match message.view() {
            gst::MessageView::Error(error) => anyhow::bail!("{}", error.error()),
            gst::MessageView::Eos(_) => return Ok(true),
            gst::MessageView::Element(_) => {
                if let Some(structure) = message.structure() {
                    if structure.name() == "splitmuxsink-fragment-closed" {
                        let location: String = structure.get("location")?;
                        let end_at = Utc::now();
                        self.closed_segments.push(ClosedSegment {
                            source: PathBuf::from(location),
                            since: Instant::now(),
                            sequence: self.next_sequence,
                            start_at: self.segment_started_at,
                            end_at,
                        });
                        self.next_sequence = self.next_sequence.saturating_add(1);
                        self.segment_started_at = end_at;
                        self.segment_started = Instant::now();
                    }
                }
            }
            _ => {}
        }
        Ok(false)
    }

    fn finalize_segments(&mut self, force: bool) -> Result<()> {
        while let Some(segment) = self.closed_segments.first() {
            let target = segment.source.with_extension("");
            match fs::rename(&segment.source, &target) {
                Ok(()) => {
                    let segment = self.closed_segments.remove(0);
                    self.view.status.lock().unwrap().last_file =
                        target.to_string_lossy().into_owned();
                    self.uploader.submit(upload::SegmentJob {
                        path: target.clone(),
                        sequence: segment.sequence,
                        start_at: segment.start_at,
                        end_at: segment.end_at,
                    });
                    self.splitting = false;
                }
                Err(_) if !force && segment.since.elapsed() < Duration::from_secs(3) => break,
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("Could not finalize {}", target.display()))
                }
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        while let Some(message) = self.bus.pop() {
            self.consume(&message)?;
        }
        self.finalize_segments(false)
    }

    fn finish(&mut self) -> Result<()> {
        self.video.end_of_stream()?;
        if let Some(audio) = &self.audio {
            audio.end_of_stream()?;
        }
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            if let Some(message) = self.bus.timed_pop(gst::ClockTime::from_mseconds(150)) {
                if self.consume(&message)? {
                    self.poll()?;
                    self.pipeline.set_state(gst::State::Null)?;
                    return self.finalize_segments(true);
                }
            }
        }
        anyhow::bail!("Timed out waiting for MP4 finalization")
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

pub fn smoke_test(url: &str, folder: &Path) -> Result<()> {
    check_plugins()?;
    fs::create_dir_all(folder)?;
    let stream = Stream {
        id: "smoke".into(),
        label: "live/smoke".into(),
        session: "initial".into(),
        url: url.parse()?,
    };
    let destination = Arc::new(Mutex::new(folder.to_path_buf()));
    let worker = Worker::new(&stream, destination.clone(), 15, upload::Config::default());
    let wait_for = |check: &dyn Fn(&Status) -> bool| -> Result<()> {
        for _ in 0..150 {
            let status = worker.view.status();
            if check(&status) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        anyhow::bail!(
            "Media smoke test timed out: {}",
            worker.view.status().message
        )
    };
    wait_for(&|_| worker.view.preview_token(-1).is_some())?;
    let frame = worker.view.preview_frame().context("No preview frame")?;
    ensure!(
        frame.size() == PREVIEW_WIDTH as usize * PREVIEW_HEIGHT as usize * 4,
        "Preview must deliver a packed 720p RGBA frame"
    );
    worker.send(Command::Start);
    wait_for(&|status| status.recording && status.seconds >= 1)?;
    worker.send(Command::SetPreview(false));
    wait_for(&|status| !status.preview_enabled && status.recording && status.seconds >= 2)?;
    ensure!(
        worker.view.preview_frame().is_none(),
        "Paused preview produced a frame"
    );
    let changed = folder.join("新目录 100%");
    fs::create_dir(&changed)?;
    *destination.lock().unwrap() = changed.clone();
    worker.send(Command::Split);
    wait_for(&|status| !status.last_file.is_empty() && status.recording)?;
    let first = worker.view.status().last_file;
    ensure!(
        worker.view.preview_frame().is_none(),
        "Splitting unexpectedly resumed preview"
    );
    worker.send(Command::SetPreview(true));
    wait_for(&|status| {
        status.preview_enabled && status.recording && worker.view.preview_frame().is_some()
    })?;
    ensure!(
        Path::new(&first).parent() == Some(folder),
        "First segment moved after the folder changed"
    );
    worker.send(Command::Stop);
    wait_for(&|status| !status.armed && status.last_file != first)?;
    let last = worker.view.status().last_file;
    ensure!(
        Path::new(&last).parent() == Some(changed.as_path()),
        "Split did not use the new folder"
    );
    Ok(())
}
