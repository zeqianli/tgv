use super::prelude::*;
use crate::rendering::{TrackFocus, colors::CURSOR_COLOR};
use gv_viewer::{
    keyboard::{InputMode, KeyboardState},
    suggestions::CommandSuggestions,
};

const SUGGESTION_ROW_HEIGHT: f32 = 22.0;
const SUGGESTION_PADDING_Y: f32 = 4.0;

/// Render the command line for command (`:`) and search (`/`) mode.
pub fn render_console(
    area: &Rect,
    keyboard_state: &KeyboardState,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), crate::Error> {
    let y = area.y + (area.height - LINE_HEIGHT) / 2.0;
    let prompt = if matches!(keyboard_state.mode, InputMode::Search(_)) {
        '/'
    } else {
        ':'
    };
    let (before_cursor, after_cursor) = keyboard_state
        .command
        .split_at(keyboard_state.command_cursor);
    let x = area.x + 4.0;
    let cursor_x = x + TextContext::default()
        .text(&format!("{prompt}{before_cursor}"))
        .width(window);
    let cursor_char = after_cursor.chars().next().unwrap_or(' ');
    let cursor_width = TextContext::default()
        .text(&cursor_char.to_string())
        .width(window)
        .max(6.0);
    fill_rect(
        Rect::new(cursor_x, y, cursor_width, LINE_HEIGHT),
        to_hsla(CURSOR_COLOR),
        window,
    );
    TextContext::default()
        .text(&format!("{prompt}{}", keyboard_state.command))
        .color(TEXT)
        .paint(x, y, LINE_HEIGHT, window, cx)?;
    Ok(())
}

pub fn render_command_suggestions(
    console_area: &Rect,
    suggestions: &CommandSuggestions,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), crate::Error> {
    let available_height = (console_area.y - 2.0 * SUGGESTION_PADDING_Y).max(0.0);
    let max_rows = (available_height / SUGGESTION_ROW_HEIGHT).floor() as usize;
    let Some(suggestion_window) = suggestions.visible_window(max_rows) else {
        return Ok(());
    };
    let height = suggestion_window.rows.len() as f32 * SUGGESTION_ROW_HEIGHT
        + 2.0 * SUGGESTION_PADDING_Y;
    let panel = Rect::new(
        console_area.x,
        console_area.y - height,
        console_area.width,
        height,
    );
    if panel.is_empty() {
        return Ok(());
    }

    let mask = gpui::ContentMask {
        bounds: super::bounds(panel),
    };
    window.with_content_mask(Some(mask), |window| -> Result<(), crate::Error> {
        fill_rect(panel, to_hsla(palette.SUGGESTION_BACKGROUND), window);
        fill_rect(
            Rect::new(panel.x, panel.y, panel.width, 1.0),
            to_hsla(crate::rendering::colors::SEPARATOR),
            window,
        );
        fill_rect(
            Rect::new(panel.x, panel.bottom() - 1.0, panel.width, 1.0),
            to_hsla(crate::rendering::colors::SEPARATOR),
            window,
        );

        let x = panel.x + 4.0;
        let label_x = x + 2.0 * CHAR_WIDTH;
        let desc_x = label_x + (suggestion_window.label_width + 3) as f32 * CHAR_WIDTH;

        for (row_index, item) in suggestion_window.rows.iter().enumerate() {
            let row_y = panel.y + SUGGESTION_PADDING_Y + row_index as f32 * SUGGESTION_ROW_HEIGHT;
            let selected = row_index == suggestion_window.selected;
            if selected {
                fill_rect(
                    Rect::new(panel.x, row_y, panel.width, SUGGESTION_ROW_HEIGHT),
                    to_hsla(palette.SUGGESTION_SELECTED_BACKGROUND),
                    window,
                );
            }

            let text_y = row_y + (SUGGESTION_ROW_HEIGHT - LINE_HEIGHT) / 2.0;
            let (label_color, desc_color) = if selected {
                (
                    palette.SUGGESTION_SELECTED_FOREGROUND,
                    palette.SUGGESTION_SELECTED_FOREGROUND,
                )
            } else {
                (
                    palette.SUGGESTION_FOREGROUND,
                    palette.SUGGESTION_DESCRIPTION_FOREGROUND,
                )
            };

            if selected {
                TextContext::default()
                    .text("›")
                    .color(label_color)
                    .bold()
                    .paint(x, text_y, LINE_HEIGHT, window, cx)?;
            }

            let mut label = TextContext::default().text(&item.label).color(label_color);
            if selected {
                label = label.bold();
            }
            label.paint(label_x, text_y, LINE_HEIGHT, window, cx)?;

            TextContext::default()
                .text(item.description)
                .color(desc_color)
                .paint(desc_x, text_y, LINE_HEIGHT, window, cx)?;
        }
        Ok(())
    })
}

/// Shows the mode and the focused track in insert mode, as vim does:
/// `-- INSERT -- peaks.bed [+]`. Normal mode shows nothing, except that with the sidebar hidden
/// the focused track's name shows on the right, like vim's ruler, so the focus is never hidden.
pub fn render_mode_line(
    area: &Rect,
    keyboard_state: &KeyboardState,
    focus: &TrackFocus,
    sidebar_hidden: bool,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), crate::Error> {
    let y = area.y + (area.height - LINE_HEIGHT) / 2.0;
    let name = if focus.modified {
        format!("{} [+]", focus.name)
    } else {
        focus.name.clone()
    };
    match keyboard_state.mode {
        InputMode::Editing(gv_viewer::keys::Mode::Insert(_)) => {
            TextContext::default()
                .text(&format!("-- INSERT -- {name}"))
                .color(palette.MODE_INSERT)
                .bold()
                .paint(area.x + 4.0, y, LINE_HEIGHT, window, cx)?;
        }
        _ if sidebar_hidden => {
            let width = TextContext::default().text(&name).width(window);
            TextContext::default().text(&name).color(MUTED_TEXT).paint(
                area.right() - width - 4.0,
                y,
                LINE_HEIGHT,
                window,
                cx,
            )?;
        }
        _ => {}
    }
    Ok(())
}
