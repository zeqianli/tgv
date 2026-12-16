use anyhow::{Context, Result, ensure};
use clap::Parser;
use gpui::{AppContext, HeadlessAppContext, MouseMoveEvent, PlatformInput, point, px};
use gv_viewer::{keyboard::InputMode, keys::KeyCode, layout::AreaKind};
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tgv_gui::{
    app::App,
    layout::{ALIGNMENT_ROW_HEIGHT, AreaType, PixelView},
    settings::{Settings, ViewerArgs},
    worker::{WorkerHandle, WorkerMessage},
};

#[derive(Parser)]
struct Capture {
    #[arg(long)]
    output: PathBuf,
    #[command(flatten)]
    viewer: ViewerArgs,
}

fn main() -> Result<()> {
    let Capture { output, viewer } = Capture::parse();
    let settings = Settings::try_from(&viewer)?;
    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::current_platform(true).text_system(),
        Arc::new(()),
        gpui_platform::current_headless_renderer,
    );
    cx.allow_parking();
    let (mut worker, events) = WorkerHandle::spawn(settings.clone(), None);
    let search = "chr17:7572659";
    worker.send(WorkerMessage::Keys(
        format!("/{search}")
            .chars()
            .map(|c| KeyCode::Char(c).into())
            .collect(),
    ));
    let handle = cx.open_window(tgv_gui::default_window_size(), |window, cx| {
        let app = cx.new(|cx| App::new(settings, worker, events, cx));
        let focus = app.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        app
    })?;
    cx.simulate_window_scale_factor_change(handle.into(), 2.);
    let start = Instant::now();
    let layout = loop {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))?;
        if let Some(layout) = cx.update(|cx| -> Result<_> {
            let app = handle.read(cx)?;
            if let Some(error) = &app.failure {
                anyhow::bail!("{error}");
            }
            Ok(if app.caught_up() {
                app.resolved_layout.clone()
            } else {
                None
            })
        })? {
            break layout;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(120),
            "capture timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let reads = layout
        .areas
        .iter()
        .find_map(|(area, rect)| matches!(area, AreaType::Alignment(_)).then_some(rect))
        .context("missing alignment")?;
    let frame = cx.update(|cx| handle.read(cx)?.frame.clone().context("missing frame"))?;
    ensure!(
        matches!(frame.keyboard_state.mode, InputMode::Search(_))
            && frame.keyboard_state.command == search,
        "missing search input in capture"
    );
    let view = PixelView {
        viewport: frame.viewport.clone(),
        offset: 0.,
    };
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(
                    px(view.x(view.viewport.focus.position, reads) + view.pixels_per_base() / 2.),
                    px(reads.y + ALIGNMENT_ROW_HEIGHT * 0.5),
                ),
                ..Default::default()
            }),
            cx,
        );
        window.draw(cx).clear(cx);
    })?;
    let image = cx.capture_screenshot(handle.into())?;
    let window = layout.window;
    let mut areas = Vec::new();
    for (area, rect) in layout.areas {
        let kind = AreaKind::from(area);
        if kind.panel_spec().is_none() {
            continue;
        }
        areas.push(json!({
            "kind": kind,
            "bounds": [rect.x, rect.y, rect.width, rect.height],
        }));
    }
    fs::create_dir_all(&output)?;
    image.save(output.join("overview.png"))?;
    let data = json!({
        "width": window.width,
        "height": window.height,
        "sidebar_width": layout.sidebar_width,
        "areas": areas,
    });
    fs::write(
        output.join("overview.json"),
        serde_json::to_string_pretty(&data)?,
    )?;
    Ok(())
}
