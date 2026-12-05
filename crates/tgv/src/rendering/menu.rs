use crate::rendering::colors::to_color;
use crate::{layout::wrap_sidebar_label, menu::ContextMenu, rendering::colors::Palette};
use gv_viewer::{
    menu::{MenuItem, MenuLevel},
    popup::TextPopup,
};
use ratatui::{buffer::Buffer, layout::Rect, style::Style};

/// Draw the context menu over everything else.
pub fn render_context_menu(buf: &mut Buffer, menu: &ContextMenu, palette: &Palette) {
    for (level, rect) in menu.menu.levels.iter().zip(&menu.rects) {
        render_level(buf, *rect, level, palette);
    }
}

fn render_level(buf: &mut Buffer, rect: Rect, level: &MenuLevel, palette: &Palette) {
    let area = rect.intersection(buf.area);
    let width = area.width as usize;
    for (index, item) in level.items.iter().enumerate().take(area.height as usize) {
        let background = if level.hovered == Some(index) && item.enabled() {
            to_color(palette.MENU_HOVER_BACKGROUND)
        } else {
            to_color(palette.MENU_BACKGROUND)
        };
        let foreground = if item.enabled() {
            to_color(palette.MENU_FOREGROUND)
        } else {
            to_color(palette.MENU_DISABLED_FOREGROUND)
        };
        let marker = if matches!(item, MenuItem::Submenu { .. }) {
            "▸"
        } else {
            ""
        };
        let label = format!(" {}", item.label());
        let text = format!(
            "{label:<padding$}{marker} ",
            padding = width.saturating_sub(marker.chars().count() + 1)
        );
        buf.set_stringn(
            area.x,
            area.y + index as u16,
            text,
            width,
            Style::default().fg(foreground).bg(background),
        );
    }
}

pub struct TextPopupLayout {
    pub lines: Vec<String>,
    content_width: usize,
    pub visible: usize,
}

impl TextPopupLayout {
    pub fn new(area: Rect, popup: &TextPopup) -> Self {
        let label_width = popup
            .rows
            .iter()
            .map(|(label, _)| label.chars().count())
            .max()
            .unwrap_or(0);
        let indent = if label_width == 0 { 0 } else { label_width + 2 };
        let content_width = popup
            .rows
            .iter()
            .map(|(_, value)| indent + value.chars().count())
            .chain([popup.title.chars().count()])
            .max()
            .unwrap_or(0)
            .min(area.width.saturating_sub(6) as usize);
        let mut lines = Vec::new();
        if content_width > indent {
            for (label, value) in &popup.rows {
                for (index, part) in wrap_sidebar_label(value, (content_width - indent) as u16)
                    .into_iter()
                    .enumerate()
                {
                    let label = if index == 0 { label.as_str() } else { "" };
                    lines.push(if indent == 0 {
                        part
                    } else {
                        format!("{label:<label_width$}  {part}")
                    });
                }
            }
        }
        let max_height = area.height.saturating_sub(2) as usize;
        let visible = if lines.len() + 2 > max_height {
            max_height.saturating_sub(3)
        } else {
            lines.len()
        };
        Self {
            lines,
            content_width,
            visible,
        }
    }
}

pub fn render_text_popup(buf: &mut Buffer, area: Rect, popup: &TextPopup, palette: &Palette) {
    let TextPopupLayout {
        lines,
        content_width,
        visible,
    } = TextPopupLayout::new(area, popup);
    if content_width == 0 || lines.is_empty() {
        return;
    }
    let overflow = visible < lines.len();
    let scroll = popup.scroll.min(lines.len() - visible);
    let mut shown: Vec<&str> = vec![popup.title.as_str(), ""];
    shown.extend(lines[scroll..scroll + visible].iter().map(String::as_str));
    let footer = format!(
        "Lines {}–{} of {}, j/k to scroll",
        scroll + 1,
        scroll + visible,
        lines.len()
    );
    if overflow {
        shown.push(&footer);
    }
    let width = content_width as u16 + 2;
    let height = shown.len() as u16;
    let panel = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    )
    .intersection(buf.area);
    let last = shown.len() - 1;
    for (row, line) in shown.iter().enumerate().take(panel.height as usize) {
        let foreground = if row == 0 || (overflow && row == last) {
            to_color(palette.MENU_DISABLED_FOREGROUND)
        } else {
            to_color(palette.MENU_FOREGROUND)
        };
        buf.set_stringn(
            panel.x,
            panel.y + row as u16,
            format!(" {line:<content_width$} "),
            panel.width as usize,
            Style::default()
                .fg(foreground)
                .bg(to_color(palette.MENU_BACKGROUND)),
        );
    }
}
