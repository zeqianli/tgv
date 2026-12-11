use crate::{
    layout::{
        ALIGNMENT_ROW_HEIGHT, AreaType, HoveringAreaType, PixelView, Rect, ReorderTarget,
        ResolvedMainLayout, row_height,
    },
    message::GuiAction,
    rendering::cytoband::CYTOBAND_TEXT_RIGHT_SPACING,
    worker::Frame,
};
use gv_core::message::{Scroll, Zoom};
use gv_core::{message::Movement, prelude::*};
use gv_viewer::{
    message::{
        Action, Anchor, ContextMenuTarget, FocusTarget, InputAction, InteractionAction,
        NavigationAction, TrackAction, UpdateLayoutAction,
    },
    prepare::hover,
    viewport::RowLayout,
};

const ZOOM_PER_PIXEL: f64 = 0.01;
const REORDER_DRAG_THRESHOLD: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReorderPreview {
    pub track: TrackId,
    pub target: Option<ReorderTarget>,
}

#[derive(Clone, Copy, PartialEq)]
enum DragState {
    Area {
        area: AreaType,
        moved: bool,
    },
    Divider(FocusTarget),
    ReorderPending {
        track: TrackId,
        press_x: f32,
        press_y: f32,
    },
    Reordering(ReorderPreview),
    Sidebar,
}

/// Mouse interaction state for the currently displayed layout.
#[derive(Clone, Default)]
pub struct MouseState {
    drag: Option<DragState>,
    last_x: f32,
    last_y: f32,
    pub hovered_divider: Option<FocusTarget>,
    /// Vertical scrolling that hasn't added up to a whole row yet.
    scroll_remainder: f32,
}

impl MouseState {
    pub fn reorder(&self) -> Option<ReorderPreview> {
        match self.drag {
            Some(DragState::Reordering(preview)) => Some(preview),
            _ => None,
        }
    }

    pub fn cancel_reorder(&mut self) -> bool {
        if matches!(
            self.drag,
            Some(DragState::ReorderPending { .. } | DragState::Reordering(_))
        ) {
            self.drag = None;
            true
        } else {
            false
        }
    }

    pub fn is_divider_highlighted(&self, area_type: &AreaType) -> bool {
        if matches!(
            self.drag,
            Some(DragState::ReorderPending { .. } | DragState::Reordering(_))
        ) {
            return false;
        }
        match area_type {
            AreaType::Divider(target) => {
                self.hovered_divider == Some(*target)
                    || self.drag == Some(DragState::Divider(*target))
            }
            _ => false,
        }
    }

    pub fn is_sidebar_divider_highlighted(&self) -> bool {
        self.drag == Some(DragState::Sidebar)
    }

    /// The area type a hovered position stands for: a track area, or the first area of a
    /// sidebar section.
    fn hovered_area(layout: &ResolvedMainLayout, hovered: HoveringAreaType) -> Option<AreaType> {
        match hovered {
            HoveringAreaType::Track(index) => Some(layout.areas[index].0),
            HoveringAreaType::Sidebar(index) => Some(layout.sidebar_sections[index].0),
            HoveringAreaType::SidebarDivider | HoveringAreaType::None => None,
        }
    }

    pub fn handle_left_mouse_down(
        &mut self,
        x: f32,
        y: f32,
        click_count: usize,
        frame: &Frame,
        layout: &ResolvedMainLayout,
        view: &PixelView,
    ) -> Result<Vec<GuiAction>, crate::Error> {
        let mut actions = Vec::new();
        let hovered = layout.get_area_type_at_position(x, y);
        self.last_x = x;
        self.last_y = y;
        // Clicking a track or its sidebar section focuses it. Hovering doesn't, so the
        // pointer can't undo a focus chosen with the keyboard.
        if let Some(target) =
            Self::hovered_area(layout, hovered).and_then(|area| area.focus_target())
        {
            actions.push(Action::Input(InputAction::Focus(target)).into());
        }
        self.drag = if let Some(target) = divider_at(layout, hovered, y) {
            Some(DragState::Divider(target))
        } else {
            match hovered {
                HoveringAreaType::SidebarDivider => Some(DragState::Sidebar),
                HoveringAreaType::Sidebar(index) => layout.sidebar_sections[index]
                    .0
                    .track_id()
                    .filter(|_| frame.track_order.ids.len() >= 2)
                    .map(|track| DragState::ReorderPending {
                        track,
                        press_x: x,
                        press_y: y,
                    }),
                HoveringAreaType::Track(track_index) => Some(DragState::Area {
                    area: layout.areas[track_index].0,
                    moved: false,
                }),
                HoveringAreaType::None => None,
            }
        };
        if let HoveringAreaType::Track(track_index) = hovered {
            let (area, rect) = layout.areas[track_index];
            // The cytoband spans the whole contig, so a click there goes to that part of
            // the contig at the same zoom.
            let bar_width = rect.width - CYTOBAND_TEXT_RIGHT_SPACING;
            if area == AreaType::Cytoband
                && x - rect.x < bar_width
                && let Some(length) = frame.state.contig_length(&view.viewport.focus)?
            {
                let fraction = f64::from(x - rect.x) / f64::from(bar_width);
                let position = ((fraction * length as f64) as u64).clamp(1, length);
                actions.push(Action::from(Movement::Position(position)).into());
            }
            // A double click zooms in around the point, as in IGV.
            if click_count == 2
                && matches!(
                    area,
                    AreaType::Alignment(_)
                        | AreaType::Coverage(_)
                        | AreaType::Sequence
                        | AreaType::GeneTrack
                        | AreaType::Variant(_)
                        | AreaType::Bed(_)
                        | AreaType::Coordinate
                )
            {
                actions.push(GuiAction::ZoomAround { factor: 2.0, x });
            }
        }
        Ok(actions)
    }

    pub fn handle_right_mouse_down(
        &mut self,
        x: f32,
        y: f32,
        layout: &ResolvedMainLayout,
        view: &PixelView,
    ) -> Vec<GuiAction> {
        if self.cancel_reorder() {
            return Vec::new();
        }
        let mut actions = Vec::new();
        let hovered = layout.get_area_type_at_position(x, y);
        let target = match hovered {
            HoveringAreaType::Sidebar(index) => Some(ContextMenuTarget::Sidebar {
                target: layout.sidebar_sections[index].0.focus_target(),
            }),
            HoveringAreaType::Track(track_index) => match &layout.areas[track_index] {
                (AreaType::Alignment(id) | AreaType::Coverage(id), area) => {
                    let (left, right) = view.bases_at(x, area);
                    Some(ContextMenuTarget::Alignment {
                        track: *id,
                        // Base actions need a single base under the pointer.
                        position: (left == right).then_some(left),
                    })
                }
                (AreaType::Bed(id) | AreaType::Variant(id), _) => {
                    Some(ContextMenuTarget::Track { track: *id })
                }
                (AreaType::Sequence | AreaType::GeneTrack, _) => Some(ContextMenuTarget::Reference),
                _ => None,
            },
            _ => None,
        };
        if let Some(target) = target {
            actions.push(
                Action::Interaction(InteractionAction::OpenContextMenu {
                    target,
                    anchor: Anchor { x, y },
                })
                .into(),
            );
        }
        actions
    }

    /// Translates pointer motion: a drag while the left button is down, or a hover.
    pub fn handle_mouse_move(
        &mut self,
        x: f32,
        y: f32,
        left_pressed: bool,
        frame: &Frame,
        layout: &ResolvedMainLayout,
        view: &PixelView,
    ) -> Result<Vec<GuiAction>, crate::Error> {
        let mut actions = Vec::new();
        let hovered = layout.get_area_type_at_position(x, y);
        self.hovered_divider = divider_at(layout, hovered, y);
        if !left_pressed {
            self.drag = None;
            actions.push(GuiAction::Hover(Self::describe(x, y, frame, layout, view)?));
            return Ok(actions);
        }
        match self.drag {
            Some(DragState::Sidebar) => {
                actions.push(
                    Action::from(UpdateLayoutAction::SetSidebarWidth(x.max(0.0) as u16)).into(),
                );
            }
            Some(DragState::Divider(target)) => {
                let delta = (y - self.last_y).round() as i32;
                if delta != 0 {
                    actions.push(
                        Action::from(UpdateLayoutAction::ResizeTrack { target, delta }).into(),
                    );
                } else {
                    // Keep the fraction of a pixel for the next move.
                    return Ok(actions);
                }
            }
            Some(DragState::ReorderPending {
                track,
                press_x,
                press_y,
            }) => {
                if (x - press_x).hypot(y - press_y) >= REORDER_DRAG_THRESHOLD {
                    self.drag = Some(DragState::Reordering(ReorderPreview {
                        track,
                        target: layout.reorder_target(y, &frame.track_order, track),
                    }));
                }
            }
            Some(DragState::Reordering(ReorderPreview { track, .. })) => {
                self.drag = Some(DragState::Reordering(ReorderPreview {
                    track,
                    target: layout.reorder_target(y, &frame.track_order, track),
                }));
            }
            Some(DragState::Area { area, moved }) => {
                let moved = moved || (x, y) != (self.last_x, self.last_y);
                self.drag = Some(DragState::Area { area, moved });
                match area {
                    AreaType::Alignment(_)
                    | AreaType::Coverage(_)
                    | AreaType::Bed(_)
                    | AreaType::Variant(_)
                    | AreaType::GeneTrack => {
                        actions.push(GuiAction::Pan {
                            pixels: x - self.last_x,
                        });
                        // A drag keeps scrolling the track where it started, even if it crosses
                        // into another.
                        if let Some(target) = scroll_target(&area)
                            && frame.viewport.tracks[&target].rows == RowLayout::Expanded
                        {
                            actions.extend(self.scroll_rows(
                                target,
                                row_height(&area),
                                self.last_y - y,
                            ));
                        }
                    }
                    AreaType::Sequence | AreaType::Coordinate => actions.push(GuiAction::Pan {
                        pixels: x - self.last_x,
                    }),
                    _ => {}
                }
            }
            None => {}
        }
        self.last_x = x;
        self.last_y = y;
        Ok(actions)
    }

    pub fn handle_mouse_up(
        &mut self,
        x: f32,
        y: f32,
        frame: &Frame,
        layout: &ResolvedMainLayout,
        view: &PixelView,
    ) -> Result<Vec<GuiAction>, crate::Error> {
        let mut actions = Vec::new();
        match self.drag.take() {
            Some(DragState::Reordering(preview)) => {
                if let Some(target) = layout.reorder_target(y, &frame.track_order, preview.track) {
                    actions.push(
                        Action::Track(TrackAction::MoveTrack {
                            track: preview.track,
                            position: target.destination,
                        })
                        .into(),
                    );
                }
            }
            // A click on a read, without dragging, shows its details.
            Some(DragState::Area {
                area: AreaType::Alignment(track),
                moved: false,
            }) => {
                if let HoveringAreaType::Track(track_index) = layout.get_area_type_at_position(x, y)
                    && let (AreaType::Alignment(id), area) = &layout.areas[track_index]
                    && *id == track
                    && let Some((_, read_id)) = read_at(frame, layout, view, track, area, x, y)?
                {
                    actions.push(
                        Action::Interaction(InteractionAction::OpenReadDetails { track, read_id })
                            .into(),
                    );
                }
            }
            Some(DragState::Area {
                area: area_type @ (AreaType::Variant(track) | AreaType::Bed(track)),
                moved: false,
            }) => {
                if let HoveringAreaType::Track(track_index) = layout.get_area_type_at_position(x, y)
                    && let (current, area) = &layout.areas[track_index]
                    && *current == area_type
                    && let Some(row) =
                        feature_row_at(view, &area_type, FocusTarget::Track(track), area, y)
                {
                    let (left, right) = view.bases_at(x, area);
                    actions.push(
                        Action::Interaction(InteractionAction::OpenFeatureDetails {
                            track,
                            contig_index: view.viewport.focus.contig_index,
                            left,
                            right,
                            y: row,
                        })
                        .into(),
                    );
                }
            }
            _ => {}
        }
        Ok(actions)
    }

    /// Translates a scroll: Control or Command zooms, a horizontal scroll pans, and a vertical
    /// scroll over an alignment scrolls its rows.
    pub fn handle_scroll(
        &mut self,
        dx: f32,
        dy: f32,
        x: f32,
        y: f32,
        zoom: bool,
        layout: &ResolvedMainLayout,
    ) -> Vec<GuiAction> {
        let HoveringAreaType::Track(track_index) = layout.get_area_type_at_position(x, y) else {
            return Vec::new();
        };
        let area = layout.areas[track_index].0;
        if matches!(
            area,
            AreaType::Console | AreaType::Error | AreaType::Divider(_)
        ) {
            return Vec::new();
        }
        if zoom {
            return vec![GuiAction::ZoomAround {
                factor: (f64::from(dy) * ZOOM_PER_PIXEL).exp(),
                x,
            }];
        }
        let mut actions = Vec::new();
        if dx != 0.0 {
            actions.push(GuiAction::Pan { pixels: dx });
        }
        if let Some(target) = scroll_target(&area) {
            actions.extend(self.scroll_rows(target, row_height(&area), -dy));
        }
        actions
    }

    /// Scrolls a track by whole rows, keeping the fraction for later. Positive pixels scroll
    /// down.
    fn scroll_rows(
        &mut self,
        target: FocusTarget,
        row_height: f32,
        pixels: f32,
    ) -> Option<GuiAction> {
        self.scroll_remainder += pixels;
        let rows = (self.scroll_remainder / row_height).trunc();
        if rows == 0.0 {
            return None;
        }
        self.scroll_remainder -= rows * row_height;
        let scroll = if rows > 0.0 {
            Scroll::Down(rows as usize)
        } else {
            Scroll::Up(-rows as usize)
        };
        Some(Action::Navigate(NavigationAction::ScrollTrack { target, scroll }).into())
    }

    /// What the message line says about the data under the pointer.
    fn describe(
        x: f32,
        y: f32,
        frame: &Frame,
        layout: &ResolvedMainLayout,
        view: &PixelView,
    ) -> Result<Option<String>, crate::Error> {
        let HoveringAreaType::Track(track_index) = layout.get_area_type_at_position(x, y) else {
            return Ok(None);
        };
        let (area_type, area) = &layout.areas[track_index];
        let state = &frame.state;
        let contig_index = view.viewport.focus.contig_index;
        let (left, right) = view.bases_at(x, area);
        let descriptions = match area_type {
            AreaType::Alignment(id) => match read_at(frame, layout, view, *id, area, x, y)? {
                Some((index, read_id)) => vec![hover::describe_read(
                    state,
                    index,
                    read_id,
                    contig_index,
                    left,
                    right,
                )?],
                None => Vec::new(),
            },
            AreaType::GeneTrack => {
                match feature_row_at(view, area_type, FocusTarget::Reference, area, y) {
                    Some(row) => hover::describe_genes(state, contig_index, left, right, row)?,
                    None => Vec::new(),
                }
            }
            AreaType::Sequence => vec![hover::describe_sequence(state, left, right)],
            AreaType::Coverage(id) => {
                let index = layout.track_registry.alignment_index(*id)?;
                vec![hover::describe_coverage(state, index, left, right)?]
            }
            AreaType::Variant(id) => {
                let index = layout.track_registry.variant_index(*id)?;
                let target = FocusTarget::Track(*id);
                match feature_row_at(view, area_type, target, area, y) {
                    Some(row) => hover::describe_variants(
                        state,
                        &frame.hgvs,
                        index,
                        contig_index,
                        left,
                        right,
                        (view.viewport.tracks[&target].rows == RowLayout::Expanded).then_some(row),
                    )?,
                    None => Vec::new(),
                }
            }
            AreaType::Bed(id) => {
                let index = layout.track_registry.bed_index(*id)?;
                match feature_row_at(view, area_type, FocusTarget::Track(*id), area, y) {
                    Some(row) => hover::describe_bed(state, index, contig_index, left, right, row)?,
                    None => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        Ok((!descriptions.is_empty()).then(|| descriptions.join("   ")))
    }
}

/// Find the read drawn at a point of an alignment track area, as `(alignment index, read ID)`.
fn read_at(
    frame: &Frame,
    layout: &ResolvedMainLayout,
    view: &PixelView,
    track: TrackId,
    area: &Rect,
    x: f32,
    y: f32,
) -> Result<Option<(usize, usize)>, crate::Error> {
    let index = layout.track_registry.alignment_index(track)?;
    if !area.contains(x, y) {
        return Ok(None);
    }
    let (left, right) = view.bases_at(x, area);
    let row = view.viewport.top(FocusTarget::Track(track))
        + ((y - area.y) / ALIGNMENT_ROW_HEIGHT) as usize;
    Ok(hover::read_at(&frame.state, index, left, right, row)?.map(|read_id| (index, read_id)))
}

fn divider_at(
    layout: &ResolvedMainLayout,
    hovered: HoveringAreaType,
    y: f32,
) -> Option<FocusTarget> {
    match hovered {
        HoveringAreaType::Track(_) | HoveringAreaType::Sidebar(_) => {
            layout.areas.iter().find_map(|(area, rect)| match area {
                AreaType::Divider(target) if y >= rect.y && y < rect.bottom() => Some(*target),
                _ => None,
            })
        }
        HoveringAreaType::SidebarDivider | HoveringAreaType::None => None,
    }
}

fn scroll_target(area: &AreaType) -> Option<FocusTarget> {
    match area {
        AreaType::Coverage(id) => Some(FocusTarget::Track(*id)),
        area => area.rows_target(),
    }
}

fn feature_row_at(
    view: &PixelView,
    area_type: &AreaType,
    target: FocusTarget,
    area: &Rect,
    y: f32,
) -> Option<u64> {
    if y < area.y {
        return None;
    }
    let offset = ((y - area.y) / row_height(area_type)) as u64;
    let track = view.viewport.tracks[&target];
    match track.rows {
        RowLayout::Collapsed => (offset == 0).then_some(0),
        RowLayout::Expanded => Some(track.top as u64 + offset),
    }
}

/// The zoom for a scale step, as the `z` and `o` keys send it.
pub fn zoom_step(zoom_in: bool) -> Action {
    Action::from(if zoom_in { Zoom::In(2) } else { Zoom::Out(2) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::MainLayout;
    use gv_core::{
        contig_header::ContigHeader, hgvs::HgvsStatus, reference::Reference, settings::FilePath,
    };
    use gv_viewer::{
        keyboard::KeyboardState,
        layout::TrackOrder,
        prepare::rows::TrackRows,
        settings::Settings,
        viewer::Scene,
        viewport::{PixelScale, TrackView, Viewport},
    };
    use rstest::rstest;
    use std::{collections::HashMap, sync::Arc};

    fn test_scene(count: usize, with_reference: bool) -> (Frame, ResolvedMainLayout, PixelView) {
        let mut settings = Settings::default();
        settings.core.reference = if with_reference {
            Reference::Hg38
        } else {
            Reference::NoReference
        };
        let mut registry = TrackRegistry::default();
        let mut labels = HashMap::new();
        let mut rows = HashMap::new();
        let mut tracks = HashMap::new();
        for index in 0..count {
            let path = format!("track-{index}.bed");
            let id = registry.push(
                RepositoryFileIndex::Bed(index),
                FilePath::BedPath(path.clone()),
            );
            labels.insert(id, path);
            rows.insert(
                FocusTarget::Track(id),
                TrackRows {
                    layout: RowLayout::Collapsed,
                    depth: 0,
                },
            );
            tracks.insert(FocusTarget::Track(id), TrackView::new(RowLayout::Collapsed));
        }
        rows.insert(
            FocusTarget::Reference,
            TrackRows {
                layout: RowLayout::Collapsed,
                depth: 0,
            },
        );
        tracks.insert(FocusTarget::Reference, TrackView::new(RowLayout::Collapsed));
        let track_order = TrackOrder::from_registry(&registry);
        let tracks_arc = Arc::new(registry);
        let layout = MainLayout::new(&settings, Arc::clone(&tracks_arc), &track_order);
        let resolved = layout.resolve(Rect::new(0.0, 0.0, 800.0, 600.0), &labels, &rows);
        let viewport = Viewport::new(Focus::default(), PixelScale::default(), tracks);
        let frame = Frame {
            revision: 0,
            state: State::new(
                settings.core.reference.clone(),
                ContigHeader::new(settings.core.reference.clone()),
            )
            .unwrap(),
            tracks: tracks_arc,
            track_order,
            track_labels: labels,
            viewport: viewport.clone(),
            track_rows: rows,
            keyboard_state: KeyboardState::default(),
            focused: FocusTarget::Reference,
            hgvs: HgvsStatus::Idle,
            focus_name: String::new(),
            focus_modified: false,
            scene: Scene::Main,
            effects: Vec::new(),
            exit: false,
        };
        let view = PixelView {
            viewport,
            offset: 0.0,
        };
        (frame, resolved, view)
    }

    #[rstest]
    #[case::first_to_second(35.0, 65.0, 0, 1, 73.0)]
    #[case::first_to_third(35.0, 90.0, 0, 2, 94.0)]
    #[case::third_to_first(85.0, 30.0, 2, 0, 28.0)]
    #[case::third_to_second(85.0, 55.0, 2, 1, 49.0)]
    fn dragging_sidebar_track_reorders_on_mouse_up(
        #[case] start_y: f32,
        #[case] end_y: f32,
        #[case] track: TrackId,
        #[case] destination: usize,
        #[case] gap_y: f32,
    ) {
        let (frame, layout, view) = test_scene(3, false);
        let mut mouse = MouseState::default();

        let down = mouse
            .handle_left_mouse_down(40.0, start_y, 1, &frame, &layout, &view)
            .unwrap();
        assert_eq!(
            down,
            vec![Action::Input(InputAction::Focus(FocusTarget::Track(track))).into()]
        );
        assert_eq!(mouse.reorder(), None);

        let moved = mouse
            .handle_mouse_move(40.0, end_y, true, &frame, &layout, &view)
            .unwrap();
        assert!(moved.is_empty());
        assert_eq!(
            mouse.reorder(),
            Some(ReorderPreview {
                track,
                target: Some(ReorderTarget {
                    destination,
                    y: gap_y,
                }),
            })
        );
        assert!(!mouse.is_divider_highlighted(&AreaType::Divider(FocusTarget::Track(0))));

        let up = mouse
            .handle_mouse_up(40.0, end_y, &frame, &layout, &view)
            .unwrap();
        assert_eq!(
            up,
            vec![
                Action::Track(TrackAction::MoveTrack {
                    track,
                    position: destination,
                })
                .into()
            ]
        );
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn small_jitter_click_in_sidebar_does_not_start_reorder() {
        let (frame, layout, view) = test_scene(3, false);
        let mut mouse = MouseState::default();

        mouse
            .handle_left_mouse_down(40.0, 35.0, 1, &frame, &layout, &view)
            .unwrap();
        mouse
            .handle_mouse_move(41.0, 37.0, true, &frame, &layout, &view)
            .unwrap();
        assert_eq!(mouse.reorder(), None);
        let up = mouse
            .handle_mouse_up(41.0, 37.0, &frame, &layout, &view)
            .unwrap();
        assert!(up.is_empty());
    }

    #[test]
    fn sidebar_divider_resizes_instead_of_reordering() {
        let (frame, layout, view) = test_scene(3, false);
        let mut mouse = MouseState::default();

        mouse
            .handle_left_mouse_down(40.0, 48.0, 1, &frame, &layout, &view)
            .unwrap();
        let moved = mouse
            .handle_mouse_move(40.0, 60.0, true, &frame, &layout, &view)
            .unwrap();
        assert_eq!(
            moved,
            vec![
                Action::from(UpdateLayoutAction::ResizeTrack {
                    target: FocusTarget::Track(0),
                    delta: 12,
                })
                .into()
            ]
        );
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn release_outside_window_cancel_and_right_click_clear_reorder() {
        let (frame, layout, view) = test_scene(3, false);
        let mut mouse = MouseState::default();

        mouse
            .handle_left_mouse_down(40.0, 35.0, 1, &frame, &layout, &view)
            .unwrap();
        mouse
            .handle_mouse_move(40.0, 90.0, true, &frame, &layout, &view)
            .unwrap();
        assert!(mouse.reorder().is_some());
        mouse
            .handle_mouse_move(40.0, 90.0, false, &frame, &layout, &view)
            .unwrap();
        assert_eq!(mouse.reorder(), None);

        mouse
            .handle_left_mouse_down(40.0, 35.0, 1, &frame, &layout, &view)
            .unwrap();
        mouse
            .handle_mouse_move(40.0, 90.0, true, &frame, &layout, &view)
            .unwrap();
        assert!(mouse.cancel_reorder());
        assert_eq!(mouse.reorder(), None);
        let up = mouse
            .handle_mouse_up(40.0, 90.0, &frame, &layout, &view)
            .unwrap();
        assert!(up.is_empty());

        mouse
            .handle_left_mouse_down(40.0, 35.0, 1, &frame, &layout, &view)
            .unwrap();
        mouse
            .handle_mouse_move(40.0, 90.0, true, &frame, &layout, &view)
            .unwrap();
        let right = mouse.handle_right_mouse_down(40.0, 90.0, &layout, &view);
        assert!(right.is_empty());
        assert_eq!(mouse.reorder(), None);
    }
}
