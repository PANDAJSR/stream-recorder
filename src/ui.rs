use crate::{
    app::{App, Settings},
    media::Command,
};
use rinui_host::cxx_qt_lib::QString;

#[cxx_qt::bridge(namespace = "recorder")]
pub mod ffi {
    #[namespace = ""]
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = rinui_host::cxx_qt_lib::QString;
    }

    unsafe extern "C++" {
        include!("factory.h");
        pub fn make_backend() -> UniquePtr<Backend>;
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
        );
        #[qinvokable]
        fn snapshot(self: &Backend) -> QString;
        #[qinvokable]
        fn preview(self: &Backend, id: QString, after: i32) -> QString;
        #[qinvokable]
        fn command(self: &Backend, id: QString, action: QString);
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
    ) {
        self.app.apply(
            request,
            Settings {
                api: api.to_string(),
                playback: playback.to_string(),
                folder: folder.to_string(),
                columns: columns.clamp(1, 4) as u8,
            },
        );
    }

    fn snapshot(&self) -> QString {
        QString::from(self.app.snapshot().as_str())
    }

    fn preview(&self, id: QString, after: i32) -> QString {
        QString::from(self.app.preview(&id.to_string(), after).as_str())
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
            _ => return,
        };
        self.app.action(id.to_string(), action);
    }
}
