use crate::layout::CellView;
use crate::rendering::colors::to_color;
use gv_viewer::{layout::RenderEvent, message::FocusTarget, popup::TextPopup, prelude::*};
mod alignment;
mod bed;
mod colors;
mod console;
mod contig_list;
mod coordinate;
mod coverage;
pub(crate) mod cytoband;
mod menu;
pub use menu::TextPopupLayout;
mod sequence;
mod sidebar;
mod status_bar;
mod track;
mod variants;

pub use alignment::{render_alignment, render_paired_alignment};
pub use bed::render_bed;
pub use colors::{DARK_THEME, Palette};
pub use console::{render_command_suggestions, render_console, render_mode_line};
pub use contig_list::render_contig_list;
pub use coordinate::render_coordinates;
pub use coverage::render_coverage;
pub use cytoband::render_cytobands;
pub use sequence::render_sequence;
pub use status_bar::render_status_bar;
pub use track::render_track;
pub use variants::render_variants;

use crate::{
    layout::{AlignmentView, AreaType, OnScreenCoordinate, ResolvedMainLayout},
    menu::ContextMenu,
    mouse::MouseState,
};

use gv_core::{message::AlignmentDisplayOption, prelude::*};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

/// What the screen shows about the focus.
pub struct TrackFocus {
    pub target: FocusTarget,
    /// The focused track's name, such as `peaks.bed` or `untitled-1`, or the reference's name.
    pub name: String,
    pub modified: bool,
}

/// Render all areas in the layout
pub fn render_main(
    buf: &mut Buffer,
    state: &mut State,
    keyboard_state: &KeyboardState,
    layout: &ResolvedMainLayout,
    alignment_view: &AlignmentView,
    mouse_state: &MouseState,
    focus: &TrackFocus,
    context_menu: Option<&ContextMenu>,
    popup: Option<&TextPopup>,
    pallete: &Palette,
    render_events: &Vec<RenderEvent>,
) -> Result<(), crate::Error> {
    // Expand render events
    let mut render_areas = Vec::new();
    let mut render_side_bar = false;

    // TODO: This chunk of code is is really bad.
    for event in render_events.iter() {
        match event {
            RenderEvent::All => {
                render_side_bar = true;
                for (area_type, _rect) in layout.areas.iter() {
                    if !render_areas.contains(area_type) {
                        render_areas.push(*area_type);
                    }
                }
            }

            RenderEvent::AllTracks => {
                for (area_type, _rect) in layout.areas.iter() {
                    if !render_areas.contains(area_type) {
                        render_areas.push(*area_type);
                    }
                }
            }

            RenderEvent::Sidebar => {
                render_side_bar = true;
            }

            RenderEvent::Area(area_type) => {
                if !render_areas.contains(area_type) {
                    render_areas.push(*area_type);
                }
            }
        }
    }

    if render_side_bar {
        let sidebar = Rect::new(
            layout.terminal_area.x,
            layout.terminal_area.y,
            layout.main_area.x.saturating_sub(layout.terminal_area.x),
            layout.terminal_area.height,
        )
        .intersection(buf.area);
        for y in sidebar.top()..sidebar.bottom() {
            for x in sidebar.left()..sidebar.right() {
                buf[(x, y)].reset();
            }
        }
        sidebar::render_sidebar(
            buf,
            state,
            keyboard_state,
            layout,
            alignment_view,
            mouse_state,
            focus,
            pallete,
            render_events,
        )?;
    }

    // Render each area based on its type
    for (area_type, rect) in layout.areas.iter() {
        if rect.width == 0
            || rect.height == 0
            || rect.y >= buf.area.bottom()
            || rect.x >= buf.area.right()
        {
            continue;
        }

        // FIXME: this is bad code
        if !render_areas.contains(area_type) {
            continue;
        }

        // Invalidated areas may render less content than they did in the previous frame.
        let clear_area = rect.intersection(buf.area);
        for y in clear_area.top()..clear_area.bottom() {
            for x in clear_area.left()..clear_area.right() {
                buf[(x, y)].reset();
            }
        }

        match area_type {
            AreaType::Cytoband => render_cytobands(rect, buf, state, alignment_view, pallete)?,
            AreaType::Coordinate => {
                render_coordinates(rect, buf, alignment_view, state)?;
            }
            AreaType::Coverage(id) => {
                let index = layout.track_registry.alignment_index(*id)?;
                if alignment_view.zoom.0 <= ColumnScale::MAX_TO_DISPLAY_ALIGNMENTS
                    && let Some(alignment) = state.alignments.get(index)
                {
                    render_coverage(rect, buf, &alignment.coverage, alignment_view, pallete)?;
                }
            }
            AreaType::Alignment(id) => {
                let index = layout.track_registry.alignment_index(*id)?;
                if alignment_view.zoom.0 <= ColumnScale::MAX_TO_DISPLAY_ALIGNMENTS {
                    let top = alignment_view.top(FocusTarget::Track(*id));
                    if state.alignment_options[index].contains(&AlignmentDisplayOption::ViewAsPairs)
                    {
                        let paired_alignment = state.paired_alignments[index]
                            .as_mut()
                            .ok_or(crate::Error::PairedAlignmentNotReady { index })?;

                        render_paired_alignment(
                            top,
                            rect,
                            buf,
                            &state.alignments[index],
                            alignment_view,
                            paired_alignment,
                            pallete,
                        )?;
                    } else {
                        render_alignment(
                            top,
                            rect,
                            buf,
                            &state.alignments[index],
                            alignment_view,
                            pallete,
                        )?;
                    }
                }
            }
            AreaType::Divider(_) => render_divider(
                rect,
                buf,
                pallete,
                mouse_state.is_divider_highlighted(area_type),
            ),
            AreaType::Sequence => {
                if alignment_view.zoom.0 <= ColumnScale::MAX_TO_DISPLAY_SEQUENCES {
                    render_sequence(rect, buf, state, alignment_view, pallete)?;
                }
            }
            AreaType::GeneTrack => {
                render_track(
                    rect,
                    buf,
                    state,
                    alignment_view,
                    alignment_view.tracks[&FocusTarget::Reference],
                    pallete,
                )?;
            }
            AreaType::Console => {
                if matches!(
                    keyboard_state.mode,
                    InputMode::Command(_) | InputMode::Search(_)
                ) {
                    render_console(rect, buf, keyboard_state)?;
                } else {
                    render_mode_line(
                        rect,
                        buf,
                        keyboard_state,
                        focus,
                        layout.sidebar_width == 0,
                        pallete,
                    );
                }
            }
            AreaType::Error => {
                render_status_bar(rect, buf, state);
            }
            AreaType::Variant(id) => {
                let index = layout.track_registry.variant_index(*id)?;
                if let Some(variants) = state.variants.get(index) {
                    render_variants(
                        rect,
                        buf,
                        variants,
                        alignment_view,
                        alignment_view.tracks[&FocusTarget::Track(*id)],
                        pallete,
                    )?;
                }
            }
            AreaType::Bed(id) => {
                let index = layout.track_registry.bed_index(*id)?;
                if let Some(bed_intervals) = state.bed_intervals.get(index) {
                    render_bed(
                        rect,
                        buf,
                        bed_intervals,
                        alignment_view,
                        alignment_view.tracks[&FocusTarget::Track(*id)],
                        pallete,
                    )?;
                }
                // Insert mode draws the cursor as one reversed column.
                if keyboard_state.shown_mode() == gv_viewer::keys::Mode::Insert(*id)
                    && let OnScreenCoordinate::OnScreen(x) =
                        alignment_view.onscreen_x_coordinate(alignment_view.focus.position, rect)
                {
                    for y in rect.top()..rect.bottom() {
                        buf[(rect.x + x as u16, y)]
                            .set_style(Style::default().add_modifier(Modifier::REVERSED));
                    }
                }
            }
            AreaType::Fill => {}
        };
    }

    if let Some(target) = mouse_state.reorder().and_then(|preview| preview.target)
        && target.y >= buf.area.top()
        && target.y < buf.area.bottom()
    {
        let area = Rect::new(
            layout.terminal_area.x,
            target.y,
            layout.terminal_area.width,
            1,
        )
        .intersection(buf.area);
        let style = Style::default()
            .fg(to_color(pallete.DROP_TARGET))
            .add_modifier(Modifier::BOLD);
        buf.set_string(area.x, area.y, "━".repeat(area.width as usize), style);
    }

    if matches!(keyboard_state.mode, InputMode::Command(_))
        && let Some((_, console_area)) = layout
            .areas
            .iter()
            .find(|(area_type, _)| *area_type == AreaType::Console)
    {
        render_command_suggestions(console_area, buf, &keyboard_state.suggestions, pallete);
    }

    // Track redraws may have overwritten part of the menu, so it is drawn on every frame.
    if let Some(menu) = context_menu {
        menu::render_context_menu(buf, menu, pallete);
    }
    if let Some(popup) = popup {
        menu::render_text_popup(buf, layout.terminal_area, popup, pallete);
    }
    Ok(())
}

fn render_divider(area: &Rect, buf: &mut Buffer, palette: &Palette, highlighted: bool) {
    let style = if highlighted {
        Style::default().bg(to_color(palette.HIGHLIGHT_COLOR))
    } else {
        Style::default()
    };

    for y in area.top()..area.bottom() {
        buf.set_string(area.x, y, "─".repeat(area.width as usize), style);
    }
}

/// Says that the track isn't loaded for this view, because the view is zoomed out too far.
pub fn render_zoom_in_notice(area: &Rect, buf: &mut Buffer, features: &str) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let message = format!("Zoom in to view {features}");
    let y = area.y + area.height.saturating_sub(1) / 2;
    buf.set_stringn(
        area.x,
        y,
        &message,
        area.width as usize,
        Style::default().fg(Color::DarkGray),
    );
}
