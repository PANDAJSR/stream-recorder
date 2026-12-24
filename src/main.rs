#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod media;
mod srs;
mod ui;
mod upload;

use anyhow::Result;
use rinui_host::{AppIdentity, HostConfig, QmlSource, RinUIHost};
use std::process::ExitCode;

fn run() -> Result<i32> {
    #[cfg(windows)]
    configure_bundled_gstreamer()?;
    gst::init()?;
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--media-test") {
        let url = args.get(2).expect("media test URL");
        let directory = args.get(3).expect("media test output directory");
        media::smoke_test(url, std::path::Path::new(directory))?;
        return Ok(0);
    }
    media::check_plugins()?;
    cxx_qt::init_crate!(stream_recorder);
    let mut host = RinUIHost::new(HostConfig {
        identity: AppIdentity::new("PANDAJSR", "Stream Recorder")
            .with_version(env!("CARGO_PKG_VERSION")),
        ..HostConfig::default()
    })?;
    host.with_theme_manager_mut(|theme| {
        theme.toggle_theme(rinui_host::cxx_qt_lib::QString::from("Light"));
    })?;
    let backend = ui::ffi::make_backend();
    let preview_source = backend.as_ref().expect("backend object").preview_source();
    host.configure_engine(|engine| {
        // Register the provider synchronously on the Qt thread. Qt owns the
        // provider and its cloned preview source until this engine is destroyed.
        unsafe {
            engine.with_raw_engine_mut(|engine| {
                ui::ffi::install_preview_provider(engine, preview_source);
            });
        }
    })?;
    host.expose_qobject("Recorder", backend)?;
    let root = host.load(&QmlSource::Url("qrc:/recorder/Main.qml".to_owned()))?;
    if args.iter().any(|arg| arg == "--smoke-test") {
        anyhow::ensure!(
            host.set_root_string_property(root.root_id, "title", "Stream Recorder"),
            "QML root has no writable window title"
        );
        host.handle().schedule_quit(800);
    }
    Ok(host.exec())
}

fn main() -> ExitCode {
    match run() {
        Ok(0) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error:#}");
            let _ = std::fs::write(
                std::env::temp_dir().join("stream-recorder-error.log"),
                format!("{error:#}"),
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn configure_bundled_gstreamer() -> Result<()> {
    let exe = std::env::current_exe()?;
    let directory = exe.parent().expect("executable directory");
    let plugins = directory.join("gst-plugins");
    let scanner = directory.join("gst-plugin-scanner.exe");
    if plugins.is_dir() {
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", plugins);
        std::env::set_var("GST_PLUGIN_SCANNER_1_0", scanner);
        let mut paths = vec![directory.to_path_buf()];
        if let Some(path) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&path));
        }
        std::env::set_var("PATH", std::env::join_paths(paths)?);
    }
    Ok(())
}
