use crate::{
    app::{App, PreviewSource, Settings},
    media::{Command, PREVIEW_HEIGHT, PREVIEW_WIDTH},
};
use rinui_host::cxx_qt_lib::{c_void, QImage, QImageFormat, QString};

#[cxx_qt::bridge(namespace = "recorder")]
pub mod ffi {
    #[namespace = ""]
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = rinui_host::cxx_qt_lib::QString;
        include!("cxx-qt-lib/qimage.h");
        type QImage = rinui_host::cxx_qt_lib::QImage;
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QQmlApplicationEngine = rinui_host::cxx_qt_lib::QQmlApplicationEngine;
    }

    unsafe extern "C++" {
        include!("factory.h");
        pub fn make_backend() -> UniquePtr<Backend>;
        pub fn install_preview_provider(
            engine: Pin<&mut QQmlApplicationEngine>,
            source: Box<PreviewSource>,
        );
    }

    extern "Rust" {
        type PreviewSource;
        fn preview_image(self: &PreviewSource, slot: u32) -> QImage;
    }

    extern "RustQt" {
        #[qobject]
        type Backend = super::BackendRust;

        #[qinvokable]
        fn settings(self: &Backend) -> QString;
        #[qinvokable]
        fn apply_settings(
            self: &Backend,
            request: i32,
            api: QString,
            playback: QString,
            folder: QString,
            columns: i32,
            segment_seconds: i32,
            webdav: QString,
            webdav_user: QString,
            webdav_password: QString,
            webdav_folder: QString,
            vps: QString,
            vps_token: QString,
            stream_key: QString,
        );
        #[qinvokable]
        fn snapshot(self: &Backend) -> QString;
        #[qinvokable]
        fn preview_token(self: &Backend, id: QString, after: i32) -> QString;
        #[qinvokable]
        fn command(self: &Backend, id: QString, action: QString);
        #[qinvokable]
        fn recording_folder_url(self: &Backend) -> QString;
        #[qinvokable]
        fn file_url(self: &Backend, path: QString) -> QString;
        #[qinvokable]
        fn file_path(self: &Backend, url: QString) -> QString;
    }
}

#[derive(Default)]
pub struct BackendRust {
    app: App,
}

impl ffi::Backend {
    fn settings(&self) -> QString {
        QString::from(
            serde_json::to_string(&self.app.settings())
                .unwrap_or_default()
                .as_str(),
        )
    }

    fn apply_settings(
        &self,
        request: i32,
        api: QString,
        playback: QString,
        folder: QString,
        columns: i32,
        segment_seconds: i32,
        webdav: QString,
        webdav_user: QString,
        webdav_password: QString,
        webdav_folder: QString,
        vps: QString,
        vps_token: QString,
        stream_key: QString,
    ) {
        self.app.apply(
            request,
            Settings {
                api: api.to_string(),
                playback: playback.to_string(),
                folder: folder.to_string(),
                columns: columns.clamp(1, 4) as u8,
                segment_seconds: segment_seconds.clamp(10, 30) as u32,
                webdav: webdav.to_string(),
                webdav_user: webdav_user.to_string(),
                webdav_password: webdav_password.to_string(),
                webdav_folder: webdav_folder.to_string(),
                vps: vps.to_string(),
                vps_token: vps_token.to_string(),
                stream_key: stream_key.to_string(),
            },
        );
    }

    fn snapshot(&self) -> QString {
        QString::from(self.app.snapshot().as_str())
    }

    pub fn preview_source(&self) -> Box<PreviewSource> {
        Box::new(self.app.preview_source())
    }

    fn preview_token(&self, id: QString, after: i32) -> QString {
        self.app
            .preview_token(&id.to_string(), after)
            .map_or_else(QString::default, |(slot, generation)| {
                QString::from(format!("{slot}/{generation}").as_str())
            })
    }

    fn recording_folder_url(&self) -> QString {
        self.app
            .settings()
            .ensure_folder()
            .ok()
            .and_then(|folder| url::Url::from_file_path(folder).ok())
            .map(|url| QString::from(url.as_str()))
            .unwrap_or_default()
    }

    fn file_url(&self, path: QString) -> QString {
        url::Url::from_file_path(path.to_string())
            .map(|url| QString::from(url.as_str()))
            .unwrap_or_default()
    }

    fn file_path(&self, url: QString) -> QString {
        url::Url::parse(&url.to_string())
            .ok()
            .and_then(|url| url.to_file_path().ok())
            .map(|path| QString::from(path.to_string_lossy().as_ref()))
            .unwrap_or_default()
    }

    fn command(&self, id: QString, action: QString) {
        let action = match action.to_string().as_str() {
            "start" => Command::Start,
            "stop" => Command::Stop,
            "split" => Command::Split,
            "pause-preview" => Command::SetPreview(false),
            "resume-preview" => Command::SetPreview(true),
            _ => return,
        };
        self.app.action(id.to_string(), action);
    }
}

impl PreviewSource {
    fn preview_image(&self, slot: u32) -> QImage {
        let Some(mapped) = self
            .buffer(slot)
            .and_then(|buffer| buffer.into_mapped_buffer_readable().ok())
        else {
            return QImage::default();
        };
        let bytes = mapped.as_slice();
        let expected = PREVIEW_WIDTH as usize * PREVIEW_HEIGHT as usize * 4;
        if bytes.len() != expected || bytes.as_ptr().align_offset(4) != 0 {
            return QImage::default();
        }

        extern "C" fn release_frame(mapping: *mut c_void) {
            // Qt calls this once when the last image sharing the mapped buffer is destroyed.
            drop(unsafe {
                Box::from_raw(mapping.cast::<gst::MappedBuffer<gst::buffer::Readable>>())
            });
        }

        let pixels = bytes.as_ptr();
        let mapping = Box::into_raw(Box::new(mapped)).cast();
        // RGBA caps fix the packed stride at width * 4. Qt only reads the pixels
        // and keeps the GStreamer buffer mapped until its last image copy is dropped.
        unsafe {
            QImage::from_raw_parts(
                pixels,
                PREVIEW_WIDTH,
                PREVIEW_HEIGHT,
                QImageFormat::Format_RGBA8888,
                release_frame,
                mapping,
            )
        }
    }
}
