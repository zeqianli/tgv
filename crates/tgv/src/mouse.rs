use crate::layout::{
    AlignmentView, AreaType, CellView, HoveringAreaType, ReorderTarget, ResolvedMainLayout,
    row_unit,
};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use gv_core::hgvs::HgvsStatus;
use gv_core::message::{Movement, Scroll};
use gv_core::prelude::*;
use gv_viewer::layout::TrackOrder;
use gv_viewer::message::{
    Action, Anchor, ContextMenuTarget, FocusTarget, InputAction, InteractionAction,
    NavigationAction, TrackAction, UpdateLayoutAction,
};
use gv_viewer::prepare::hover;
use gv_viewer::viewport::RowLayout;
use ratatui::layout::Rect;

/// Columns panned per Shift+wheel notch. A wheel notch is coarser than a trackpad's
/// horizontal scroll events, which pan one column each.
const SHIFT_SCROLL_COLUMNS: u64 = 3;

/// Find the read drawn at a cell of an alignment track area, as `(alignment index, read ID)`.
fn read_at(
    state: &State,
    layout: &ResolvedMainLayout,
    alignment_view: &AlignmentView,
    track: TrackId,
    area: &Rect,
    column: u16,
    row: u16,
) -> Result<Option<(usize, usize)>, crate::Error> {
    let index = layout.track_registry.alignment_index(track)?;
    let (Some((left, right)), Some(y)) = (
        alignment_view.coordinates_of_onscreen_x(column, area),
        alignment_view.coordinate_of_onscreen_y(FocusTarget::Track(track), row, area),
    ) else {
        return Ok(None);
    };
    Ok(hover::read_at(state, index, left, right, y)?.map(|read_id| (index, read_id)))
}

fn feature_row_at(
    alignment_view: &AlignmentView,
    area_type: &AreaType,
    target: FocusTarget,
    area: &Rect,
    row: u16,
) -> Option<u64> {
    let offset = u64::from(row.checked_sub(area.y)? / row_unit(area_type));
    let view = alignment_view.tracks[&target];
    match view.rows {
        RowLayout::Collapsed => (offset == 0).then_some(0),
        RowLayout::Expanded => Some(view.top as u64 + offset),
    }
}

fn section_target(area: &AreaType) -> Option<FocusTarget> {
    match area {
        AreaType::Divider(target) => Some(*target),
        area => area.focus_target(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReorderPreview {
    pub track: TrackId,
    pub target: Option<ReorderTarget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragState {
    Area { area: AreaType, moved: bool },
    Divider(FocusTarget),
    ReorderPending(TrackId),
    Reordering(ReorderPreview),
    Sidebar,
}

/// Mouse interaction state for the currently displayed layout.
#[derive(Default)]
pub struct MouseState {
    drag: Option<DragState>,
    last_x: u16,
    last_y: u16,
    pub hovered_divider: Option<FocusTarget>,

    /// The cell of the last handled motion event. Terminals can report several motion events
    /// within one cell, which would otherwise repeat the hover lookup and redraw. Reset this
    /// whenever the state under the cursor may have changed.
    pub last_hover: Option<(u16, u16)>,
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
            Some(DragState::ReorderPending(_) | DragState::Reordering(_))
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
            Some(DragState::ReorderPending(_) | DragState::Reordering(_))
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

    /// Translate a mouse event into app messages using the last rendered layout.
    pub fn handle_mouse_event(
        &mut self,
        state: &State,
        hgvs: &HgvsStatus,
        layout: &ResolvedMainLayout,
        track_order: &TrackOrder,
        alignment_view: &AlignmentView,
        event: MouseEvent,
    ) -> Result<Vec<Action>, crate::Error> {
        let cell = (event.column, event.row);
        if event.kind == MouseEventKind::Moved {
            if self.last_hover == Some(cell) {
                return Ok(Vec::new());
            }
            self.last_hover = Some(cell);
        } else {
            self.last_hover = None;
        }

        let mut messages = Vec::new();
        // Pans move by whole columns.
        let column = alignment_view.zoom.0;
        let hovered = layout.get_area_type_at_position(event.column, event.row);
        self.hovered_divider = match hovered {
            HoveringAreaType::Track(index) | HoveringAreaType::Sidebar(index) => {
                match layout.areas[index].0 {
                    AreaType::Divider(target) => Some(target),
                    _ => None,
                }
            }
            _ => None,
        };

        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.last_x = event.column;
                self.last_y = event.row;
                // Clicking a track or its sidebar section focuses it. Hovering doesn't, so the
                // pointer can't undo a focus chosen with the keyboard.
                if let HoveringAreaType::Track(index) | HoveringAreaType::Sidebar(index) = hovered
                    && let Some(target) = layout.areas[index].0.focus_target()
                {
                    messages.push(Action::Input(InputAction::Focus(target)));
                }
                self.drag = if let Some(target) = self.hovered_divider {
                    Some(DragState::Divider(target))
                } else {
                    match hovered {
                        HoveringAreaType::SidebarDivider => Some(DragState::Sidebar),
                        HoveringAreaType::Sidebar(index) => layout.areas[index]
                            .0
                            .track_id()
                            .filter(|_| track_order.ids.len() >= 2)
                            .map(DragState::ReorderPending),
                        HoveringAreaType::Track(track_index) => Some(DragState::Area {
                            area: layout.areas[track_index].0,
                            moved: false,
                        }),
                        HoveringAreaType::None => None,
                    }
                };
                if let HoveringAreaType::Track(track_index) = hovered {
                    let area = layout.areas[track_index].0;
                    // The cytoband spans the whole contig, so a click there goes to that part of
                    // the contig at the same zoom.
                    let rect = layout.areas[track_index].1;
                    let bar_width = rect
                        .width
                        .saturating_sub(crate::rendering::cytoband::CYTOBAND_TEXT_RIGHT_SPACING);
                    if area == AreaType::Cytoband
                        && event.column - rect.x < bar_width
                        && let Some(length) = state.contig_length(&alignment_view.focus)?
                    {
                        // Aim at the middle of the clicked column.
                        let fraction =
                            (f64::from(event.column - rect.x) + 0.5) / f64::from(bar_width);
                        let position = ((fraction * length as f64) as u64).clamp(1, length);
                        messages.push(Movement::Position(position).into());
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if self.cancel_reorder() {
                    return Ok(messages);
                }
                let target = match hovered {
                    HoveringAreaType::Sidebar(index) => Some(ContextMenuTarget::Sidebar {
                        target: section_target(&layout.areas[index].0),
                    }),
                    HoveringAreaType::Track(track_index) => match &layout.areas[track_index] {
                        (AreaType::Alignment(id) | AreaType::Coverage(id), area) => {
                            Some(ContextMenuTarget::Alignment {
                                track: *id,
                                // Base actions need a single base under the cursor.
                                position: alignment_view
                                    .coordinates_of_onscreen_x(event.column, area)
                                    .and_then(|(left, right)| (left == right).then_some(left)),
                            })
                        }
                        (AreaType::Bed(id) | AreaType::Variant(id), _) => {
                            Some(ContextMenuTarget::Track { track: *id })
                        }
                        (AreaType::Sequence | AreaType::GeneTrack, _) => {
                            Some(ContextMenuTarget::Reference)
                        }
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(target) = target {
                    messages.push(Action::Interaction(InteractionAction::OpenContextMenu {
                        target,
                        anchor: Anchor {
                            x: f32::from(event.column),
                            y: f32::from(event.row),
                        },
                    }));
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let moved_cell = (event.column, event.row) != (self.last_x, self.last_y);
                match self.drag {
                    Some(DragState::Sidebar) => {
                        messages.push(Action::from(UpdateLayoutAction::SetSidebarWidth(
                            event.column,
                        )));
                    }
                    Some(DragState::Divider(target)) => {
                        let delta = event.row as i32 - self.last_y as i32;
                        if delta != 0 {
                            messages.push(Action::from(UpdateLayoutAction::ResizeTrack {
                                target,
                                delta,
                            }));
                        }
                    }
                    Some(DragState::ReorderPending(track)) => {
                        if moved_cell {
                            self.drag = Some(DragState::Reordering(ReorderPreview {
                                track,
                                target: layout.reorder_target(event.row, track_order, track),
                            }));
                        }
                    }
                    Some(DragState::Reordering(ReorderPreview { track, .. })) => {
                        self.drag = Some(DragState::Reordering(ReorderPreview {
                            track,
                            target: layout.reorder_target(event.row, track_order, track),
                        }));
                    }
                    Some(DragState::Area { area, moved }) => {
                        self.drag = Some(DragState::Area {
                            area,
                            moved: moved || moved_cell,
                        });
                        let scroll_target = match area {
                            AreaType::Coverage(id) => Some(FocusTarget::Track(id)),
                            area => area.rows_target(),
                        };
                        if let Some(target) = scroll_target {
                            if event.column < self.last_x {
                                messages.push(Movement::Right(column).into());
                            } else if event.column > self.last_x {
                                messages.push(Movement::Left(column).into());
                            }
                            // A drag keeps scrolling the track where it started, even if it
                            // crosses into another.
                            if event.row != self.last_y {
                                messages.push(Action::Navigate(NavigationAction::ScrollTrack {
                                    target,
                                    scroll: if event.row > self.last_y {
                                        Scroll::Up(1)
                                    } else {
                                        Scroll::Down(1)
                                    },
                                }));
                            }
                        }
                    }
                    None => {}
                }
                self.last_x = event.column;
                self.last_y = event.row;
            }
            MouseEventKind::Up(MouseButton::Left) => match self.drag.take() {
                Some(DragState::Reordering(preview)) => {
                    if let Some(target) =
                        layout.reorder_target(event.row, track_order, preview.track)
                    {
                        messages.push(Action::Track(TrackAction::MoveTrack {
                            track: preview.track,
                            position: target.destination,
                        }));
                    }
                }
                Some(DragState::Area {
                    area: AreaType::Alignment(track),
                    moved: false,
                }) => {
                    if let HoveringAreaType::Track(track_index) = hovered
                        && let (AreaType::Alignment(id), area) = &layout.areas[track_index]
                        && *id == track
                        && let Some((_, read_id)) = read_at(
                            state,
                            layout,
                            alignment_view,
                            track,
                            area,
                            event.column,
                            event.row,
                        )?
                    {
                        messages.push(Action::Interaction(InteractionAction::OpenReadDetails {
                            track,
                            read_id,
                        }));
                    }
                }
                Some(DragState::Area {
                    area: area_type @ (AreaType::Variant(track) | AreaType::Bed(track)),
                    moved: false,
                }) => {
                    if let HoveringAreaType::Track(track_index) = hovered
                        && let (current, area) = &layout.areas[track_index]
                        && *current == area_type
                        && let Some((left, right)) =
                            alignment_view.coordinates_of_onscreen_x(event.column, area)
                        && let Some(y) = feature_row_at(
                            alignment_view,
                            &area_type,
                            FocusTarget::Track(track),
                            area,
                            event.row,
                        )
                    {
                        messages.push(Action::Interaction(InteractionAction::OpenFeatureDetails {
                            track,
                            contig_index: alignment_view.focus.contig_index,
                            left,
                            right,
                            y,
                        }));
                    }
                }
                _ => {}
            },
            MouseEventKind::Moved => {
                if let HoveringAreaType::Track(track_index) = hovered {
                    let (area_type, area) = &layout.areas[track_index];
                    let contig_index = alignment_view.focus.contig_index;
                    let Some((left, right)) =
                        alignment_view.coordinates_of_onscreen_x(event.column, area)
                    else {
                        return Ok(messages);
                    };
                    let descriptions = match area_type {
                        AreaType::Alignment(id) => {
                            match read_at(
                                state,
                                layout,
                                alignment_view,
                                *id,
                                area,
                                event.column,
                                event.row,
                            )? {
                                Some((index, read_id)) => vec![hover::describe_read(
                                    state,
                                    index,
                                    read_id,
                                    contig_index,
                                    left,
                                    right,
                                )?],
                                None => Vec::new(),
                            }
                        }
                        AreaType::GeneTrack => match feature_row_at(
                            alignment_view,
                            area_type,
                            FocusTarget::Reference,
                            area,
                            event.row,
                        ) {
                            Some(y) => hover::describe_genes(state, contig_index, left, right, y)?,
                            None => Vec::new(),
                        },
                        AreaType::Sequence => vec![hover::describe_sequence(state, left, right)],
                        AreaType::Coverage(id) => {
                            let index = layout.track_registry.alignment_index(*id)?;
                            vec![hover::describe_coverage(state, index, left, right)?]
                        }
                        AreaType::Variant(id) => {
                            let index = layout.track_registry.variant_index(*id)?;
                            let target = FocusTarget::Track(*id);
                            match feature_row_at(alignment_view, area_type, target, area, event.row)
                            {
                                Some(y) => hover::describe_variants(
                                    state,
                                    hgvs,
                                    index,
                                    contig_index,
                                    left,
                                    right,
                                    (alignment_view.tracks[&target].rows == RowLayout::Expanded)
                                        .then_some(y),
                                )?,
                                None => Vec::new(),
                            }
                        }
                        AreaType::Bed(id) => {
                            let index = layout.track_registry.bed_index(*id)?;
                            match feature_row_at(
                                alignment_view,
                                area_type,
                                FocusTarget::Track(*id),
                                area,
                                event.row,
                            ) {
                                Some(y) => {
                                    hover::describe_bed(state, index, contig_index, left, right, y)?
                                }
                                None => Vec::new(),
                            }
                        }
                        _ => Vec::new(),
                    };
                    messages.extend(descriptions.into_iter().map(Action::message));
                }
            }
            // Shift turns the vertical wheel into horizontal panning, as in browsers.
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp
                if event.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                if matches!(hovered, HoveringAreaType::Track(_)) {
                    let movement = if event.kind == MouseEventKind::ScrollDown {
                        Movement::Right(SHIFT_SCROLL_COLUMNS * column)
                    } else {
                        Movement::Left(SHIFT_SCROLL_COLUMNS * column)
                    };
                    messages.push(movement.into());
                }
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                if let HoveringAreaType::Track(track_index) = hovered
                    && let Some(target) = match layout.areas[track_index].0 {
                        AreaType::Coverage(id) => Some(FocusTarget::Track(id)),
                        area => area.rows_target(),
                    }
                {
                    messages.push(Action::Navigate(NavigationAction::ScrollTrack {
                        target,
                        scroll: if matches!(event.kind, MouseEventKind::ScrollDown) {
                            Scroll::Down(1)
                        } else {
                            Scroll::Up(1)
                        },
                    }));
                }
            }
            MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight => {
                if matches!(hovered, HoveringAreaType::Track(_)) {
                    let movement = if matches!(event.kind, MouseEventKind::ScrollLeft) {
                        Movement::Left(column)
                    } else {
                        Movement::Right(column)
                    };
                    messages.push(movement.into());
                }
            }
            _ => {}
        }
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::MainLayout;
    use gv_core::{contig_header::ContigHeader, reference::Reference, settings::FilePath};
    use gv_viewer::{
        layout::TrackOrder,
        prepare::rows::TrackRows,
        settings::Settings,
        viewport::{ColumnScale, TrackView},
    };
    use rstest::rstest;
    use std::{collections::HashMap, sync::Arc};

    fn bed_layout(
        count: usize,
        with_reference: bool,
    ) -> (State, ResolvedMainLayout, TrackOrder, AlignmentView) {
        let mut settings = Settings::default();
        settings.core.reference = if with_reference {
            Reference::Hg38
        } else {
            Reference::NoReference
        };
        let mut registry = TrackRegistry::default();
        let mut rows = HashMap::new();
        let mut tracks = HashMap::new();
        for index in 0..count {
            let path = format!("track-{index}.bed");
            let id = registry.push(RepositoryFileIndex::Bed(index), FilePath::BedPath(path));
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
        let layout = MainLayout::new(&settings, Arc::new(registry), &track_order);
        let resolved =
            layout.resolve_with_labels(Rect::new(0, 0, 80, 24), &rows, |_| "track.bed".to_owned());
        let state = State::new(
            settings.core.reference.clone(),
            ContigHeader::new(settings.core.reference.clone()),
        )
        .unwrap();
        let view = AlignmentView::new(Focus::default(), ColumnScale::default(), tracks);
        (state, resolved, track_order, view)
    }

    fn mouse_event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[rstest]
    #[case::first_to_second(2, 4, 0, 1, 5)]
    #[case::first_to_third(2, 6, 0, 2, 7)]
    #[case::third_to_first(6, 2, 2, 0, 1)]
    #[case::third_to_second(6, 4, 2, 1, 3)]
    fn dragging_sidebar_track_reorders_on_release(
        #[case] start_row: u16,
        #[case] end_row: u16,
        #[case] track: TrackId,
        #[case] destination: usize,
        #[case] gap_y: u16,
    ) {
        let (state, layout, order, view) = bed_layout(3, false);
        let mut mouse = MouseState::default();

        let down = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, start_row),
            )
            .unwrap();
        assert_eq!(
            down,
            vec![Action::Input(InputAction::Focus(FocusTarget::Track(track)))]
        );
        assert_eq!(mouse.reorder(), None);

        let drag = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, end_row),
            )
            .unwrap();
        assert!(drag.is_empty());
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
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Up(MouseButton::Left), 4, end_row),
            )
            .unwrap();
        assert_eq!(
            up,
            vec![Action::Track(TrackAction::MoveTrack {
                track,
                position: destination,
            })]
        );
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn clicking_sidebar_track_without_dragging_only_focuses() {
        let (state, layout, order, view) = bed_layout(3, false);
        let mut mouse = MouseState::default();

        let down = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, 2),
            )
            .unwrap();
        assert_eq!(
            down,
            vec![Action::Input(InputAction::Focus(FocusTarget::Track(0)))]
        );
        let up = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Up(MouseButton::Left), 4, 2),
            )
            .unwrap();
        assert!(up.is_empty());
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn dragging_back_to_original_position_does_not_move() {
        let (state, layout, order, view) = bed_layout(3, false);
        let mut mouse = MouseState::default();

        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, 2),
            )
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, 6),
            )
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, 2),
            )
            .unwrap();
        assert_eq!(
            mouse.reorder(),
            Some(ReorderPreview {
                track: 0,
                target: None,
            })
        );
        let up = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Up(MouseButton::Left), 4, 2),
            )
            .unwrap();
        assert!(up.is_empty());
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn sidebar_divider_resizes_instead_of_reordering() {
        let (state, layout, order, view) = bed_layout(3, false);
        let mut mouse = MouseState::default();

        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, 3),
            )
            .unwrap();
        let drag = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, 5),
            )
            .unwrap();
        assert_eq!(
            drag,
            vec![Action::from(UpdateLayoutAction::ResizeTrack {
                target: FocusTarget::Track(0),
                delta: 2,
            })]
        );
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn cancel_and_right_click_abort_reorder() {
        let (state, layout, order, view) = bed_layout(3, false);
        let mut mouse = MouseState::default();

        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, 2),
            )
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, 6),
            )
            .unwrap();
        assert!(mouse.cancel_reorder());
        assert_eq!(mouse.reorder(), None);
        let up = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Up(MouseButton::Left), 4, 6),
            )
            .unwrap();
        assert!(up.is_empty());

        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, 2),
            )
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, 6),
            )
            .unwrap();
        let right = mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Right), 4, 6),
            )
            .unwrap();
        assert!(right.is_empty());
        assert_eq!(mouse.reorder(), None);
    }

    #[test]
    fn single_track_and_reference_do_not_start_reorder() {
        let (state, layout, order, view) = bed_layout(1, true);
        let mut mouse = MouseState::default();

        let track_row = layout
            .areas
            .iter()
            .find_map(|(area, rect)| (*area == AreaType::Bed(0)).then_some(rect.y))
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, track_row),
            )
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, track_row + 3),
            )
            .unwrap();
        assert_eq!(mouse.reorder(), None);

        let (state, layout, order, view) = bed_layout(2, true);
        let ref_row = layout
            .areas
            .iter()
            .find_map(|(area, rect)| (*area == AreaType::GeneTrack).then_some(rect.y))
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Down(MouseButton::Left), 4, ref_row),
            )
            .unwrap();
        mouse
            .handle_mouse_event(
                &state,
                &HgvsStatus::Idle,
                &layout,
                &order,
                &view,
                mouse_event(MouseEventKind::Drag(MouseButton::Left), 4, 2),
            )
            .unwrap();
        assert_eq!(mouse.reorder(), None);
    }
}
