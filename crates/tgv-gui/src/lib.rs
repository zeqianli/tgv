//! A graphical genome viewer with TGV's keys and layout.
//!
//! The modules mirror the terminal UI in the `tgv` crate: `app`, `keys`, `layout`, `mouse`,
//! `menu`, `settings`, and `rendering` do in a window what their namesakes do in a terminal.
//! `worker` has no terminal counterpart: it runs the shared viewer on its own thread, so
//! loading data never blocks the window.

pub mod app;
pub mod error;
pub mod keys;
pub mod layout;
pub mod menu;
pub mod message;
pub mod mouse;
pub mod rendering;
pub mod settings;
pub mod worker;

pub use error::Error;

use app::App;
use clap::Parser;
use gpui::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gv_core::logging::{init_file_logging_with_level, timestamped_log_file_name};
use gv_core::settings::expand_tilde;
use settings::{Cli, resolve_settings};
use std::path::PathBuf;
use worker::WorkerHandle;

pub fn default_window_size() -> gpui::Size<gpui::Pixels> {
    size(px(1280.0), px(820.0))
}

pub fn run() -> Result<(), Error> {
    let cli = Cli::parse();
    let log_path = default_log_file_path();
    let log_level = if cli.viewer.debug {
        log::LevelFilter::Trace
    } else {
        log::LevelFilter::Info
    };
    init_file_logging_with_level(&log_path, log_level)?;
    log::info!("Logging to {}", log_path.display());

    // Only touch session files when the user explicitly resumes a session.
    let (settings, startup_message) = resolve_settings(cli)?;
    log::info!(
        "Settings are ready: session={:?} reference={} tracks={}",
        settings.session_path,
        settings.core.reference,
        settings.files.len(),
    );

    // The worker opens the dataset while the window starts.
    let (worker, events) = WorkerHandle::spawn(settings.clone(), startup_message);
    gpui_platform::application().run(move |cx| {
        let bounds = Bounds::centered(None, default_window_size(), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("TGV".into()),
                    ..Default::default()
                }),
                app_id: Some(option_env!("TGV_APP_ID").unwrap_or("tgv-gui").into()),
                ..Default::default()
            },
            |window, cx| {
                let app = cx.new(|cx| App::new(settings, worker, events, cx));
                let focus_handle = app.read(cx).focus_handle.clone();
                window.focus(&focus_handle, cx);
                // Closing the window quits through the viewer, which refuses while tracks have
                // unsaved changes.
                let weak = app.downgrade();
                window.on_window_should_close(cx, move |_, cx| {
                    weak.update(cx, |app, cx| app.request_quit(cx))
                        .unwrap_or(true)
                });
                app
            },
        );
        cx.spawn(async move |cx| {
            let result = window.await;
            cx.update(|cx| match result {
                Ok(_) => cx.activate(true),
                Err(error) => {
                    log::error!("Failed to open the window: {error}");
                    cx.quit();
                }
            });
        })
        .detach();
    });
    log::info!("The window closed");
    Ok(())
}

fn default_log_file_path() -> PathBuf {
    PathBuf::from(expand_tilde("~/.tgv").as_ref()).join(timestamped_log_file_name())
}
