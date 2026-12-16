use crate::rendering::colors::to_color;
use crate::rendering::{TrackFocus, colors::Palette};
use gv_viewer::{
    keyboard::{InputMode, KeyboardState},
    suggestions::CommandSuggestions,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use unicode_width::UnicodeWidthStr;

/// Render the command line for command (`:`) and search (`/`) mode.
const MIN_AREA_WIDTH: u16 = 2;
const MIN_AREA_HEIGHT: u16 = 1;
pub fn render_console(
    area: &Rect,
    buf: &mut Buffer,
    buffer: &KeyboardState,
) -> Result<(), crate::Error> {
    if area.width < MIN_AREA_WIDTH || area.height < MIN_AREA_HEIGHT {
        return Ok(());
    }

    let (before_cursor, after_cursor) = buffer.command.split_at(buffer.command_cursor);
    let cursor_char = after_cursor.chars().next().unwrap_or(' ');
    let cursor_char_position = 1 + before_cursor.width();
    let cursor_char_style = Style::default().bg(Color::Red);

    buf.set_stringn(
        area.x,
        area.y,
        format!(
            "{}{}",
            if matches!(buffer.mode, InputMode::Search(_)) {
                '/'
            } else {
                ':'
            },
            buffer.command
        ),
        area.width as usize,
        Style::default(),
    );
    if cursor_char_position < area.width as usize {
        buf.set_stringn(
            area.x + cursor_char_position as u16,
            area.y,
            cursor_char.to_string(),
            area.width as usize - cursor_char_position,
            cursor_char_style,
        );
    }
    Ok(())
}

pub fn render_command_suggestions(
    console_area: &Rect,
    buf: &mut Buffer,
    suggestions: &CommandSuggestions,
    palette: &Palette,
) {
    let available_height = console_area.y.saturating_sub(buf.area.top()) as usize;
    let Some(window) = suggestions.visible_window(available_height) else {
        return;
    };
    let height = window.rows.len() as u16;
    let panel = Rect::new(
        console_area.x,
        console_area.y - height,
        console_area.width,
        height,
    )
    .intersection(buf.area);
    let width = panel.width as usize;
    if width == 0 || panel.height == 0 {
        return;
    }

    let desc_offset = 2 + window.label_width + 2;
    for (row_index, item) in window.rows.iter().enumerate().take(panel.height as usize) {
        let y = panel.y + row_index as u16;
        let selected = row_index == window.selected;
        let bg = to_color(if selected {
            palette.SUGGESTION_SELECTED_BACKGROUND
        } else {
            palette.SUGGESTION_BACKGROUND
        });
        let label_fg = to_color(if selected {
            palette.SUGGESTION_SELECTED_FOREGROUND
        } else {
            palette.SUGGESTION_FOREGROUND
        });
        let desc_fg = to_color(if selected {
            palette.SUGGESTION_SELECTED_FOREGROUND
        } else {
            palette.SUGGESTION_DESCRIPTION_FOREGROUND
        });

        let row_style = Style::default().bg(bg);
        for x in panel.left()..panel.right() {
            let cell = &mut buf[(x, y)];
            cell.reset();
            cell.set_style(row_style);
        }

        let indicator = if selected { "› " } else { "  " };
        let mut label_style = Style::default().fg(label_fg).bg(bg);
        if selected {
            label_style = label_style.add_modifier(Modifier::BOLD);
        }
        buf.set_stringn(
            panel.x,
            y,
            format!("{indicator}{}", item.label),
            width,
            label_style,
        );
        if desc_offset < width {
            buf.set_stringn(
                panel.x + desc_offset as u16,
                y,
                item.description,
                width - desc_offset,
                Style::default().fg(desc_fg).bg(bg),
            );
        }
    }
}

/// Shows the mode and the focused track in insert mode, as vim does:
/// `-- INSERT -- peaks.bed [+]`. Normal mode shows nothing, except that with the sidebar hidden
/// the focused track's name shows on the right, like vim's ruler, so the focus is never hidden.
pub fn render_mode_line(
    area: &Rect,
    buf: &mut Buffer,
    keyboard_state: &KeyboardState,
    focus: &TrackFocus,
    sidebar_hidden: bool,
    palette: &Palette,
) {
    let name = if focus.modified {
        format!("{} [+]", focus.name)
    } else {
        focus.name.clone()
    };
    match keyboard_state.mode {
        InputMode::Editing(gv_viewer::keys::Mode::Insert(_)) => {
            buf.set_stringn(
                area.x,
                area.y,
                format!("-- INSERT -- {name}"),
                area.width as usize,
                Style::default()
                    .fg(to_color(palette.MODE_INSERT))
                    .add_modifier(Modifier::BOLD),
            );
        }
        _ if sidebar_hidden => {
            let width = name.chars().count().min(area.width as usize);
            buf.set_stringn(
                area.right() - width as u16,
                area.y,
                name,
                width,
                Style::default().fg(Color::Gray),
            );
        }
        _ => {}
    }
}
