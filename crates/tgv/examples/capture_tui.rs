use clap::Parser;
use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use gv_viewer::{
    keyboard::InputMode,
    keys::{Key, KeyCode},
    layout::{AreaKind, RenderEvent},
};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    buffer::Buffer,
    layout::Rect,
};
use serde_json::json;
use std::{error::Error, fs, path::PathBuf};
use tgv::{
    app::App,
    layout::{AreaType, CellView, OnScreenCoordinate},
    settings::{Settings, ViewerArgs},
};

const COLS: u16 = 140;
const ROWS: u16 = 44;

#[derive(Parser)]
struct Capture {
    #[arg(long)]
    output: PathBuf,
    #[command(flatten)]
    viewer: ViewerArgs,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Capture { output, viewer } = Capture::parse();
    let settings = Settings::try_from(&viewer)?;
    let area = Rect::new(0, 0, COLS, ROWS);
    let mut app = App::new(settings).await?;
    app.resolve_layout(area)?;
    app.start().await?;
    app.resolve_layout(area)?;

    let search = "chr17:7572659";
    for ch in format!("/{search}").chars() {
        let actions = app
            .viewer
            .keyboard_state
            .handle_key_event(Key::from(KeyCode::Char(ch)), &app.viewer.dataset.view)?;
        app.handle(actions).await?;
    }
    if !(matches!(app.viewer.keyboard_state.mode, InputMode::Search(_))
        && app.viewer.keyboard_state.command == search)
    {
        return Err("missing search input in capture".into());
    }

    let alignment_rect = app
        .resolved_layout
        .areas
        .iter()
        .find_map(|(area, rect)| matches!(area, AreaType::Alignment(_)).then_some(*rect))
        .ok_or("missing alignment")?;
    let OnScreenCoordinate::OnScreen(focus_x) = app
        .viewer
        .viewport
        .onscreen_x_coordinate(app.viewer.viewport.focus.position, &alignment_rect)
    else {
        return Err("focus position is off-screen".into());
    };
    let hover_actions = app.mouse_state.handle_mouse_event(
        &app.viewer.dataset.view,
        &app.viewer.hgvs,
        &app.resolved_layout,
        &app.viewer.track_order,
        &app.viewer.viewport,
        MouseEvent {
            kind: MouseEventKind::Moved,
            column: alignment_rect.x + focus_x as u16,
            row: alignment_rect.y,
            modifiers: KeyModifiers::NONE,
        },
    )?;
    app.handle(hover_actions).await?;

    let mut buf = Buffer::empty(area);
    app.render(&mut buf, &vec![RenderEvent::All])?;

    let empty = Buffer::empty(area);
    let mut ansi = Vec::new();
    {
        let mut backend = CrosstermBackend::new(&mut ansi);
        backend.hide_cursor()?;
        backend.clear()?;
        backend.draw(empty.diff(&buf).into_iter())?;
        Backend::flush(&mut backend)?;
    }

    let mut areas = Vec::new();
    for &(area_type, rect) in &app.resolved_layout.areas {
        let kind = AreaKind::from(area_type);
        if kind.panel_spec().is_none() {
            continue;
        }
        areas.push(json!({
            "kind": kind,
            "bounds": [rect.x, rect.y, rect.width, rect.height],
        }));
    }

    let data = json!({
        "cols": COLS,
        "rows": ROWS,
        "sidebar_width": app.resolved_layout.sidebar_width,
        "areas": areas,
    });

    app.close().await?;

    fs::create_dir_all(&output)?;
    fs::write(output.join("frame.ansi"), ansi)?;
    fs::write(
        output.join("cells.json"),
        serde_json::to_string_pretty(&data)?,
    )?;
    Ok(())
}
