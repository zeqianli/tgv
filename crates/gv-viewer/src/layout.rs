use crate::{
    macros::{layout_areas, panel_spec},
    message::FocusTarget,
};
use gv_core::{prelude::*, reference::Reference};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TrackOrder {
    pub ids: Vec<TrackId>,
}

impl From<Vec<TrackId>> for TrackOrder {
    fn from(ids: Vec<TrackId>) -> Self {
        Self { ids }
    }
}

impl TrackOrder {
    pub fn from_registry(registry: &TrackRegistry) -> Self {
        Self {
            ids: registry.entries.iter().map(|entry| entry.id).collect(),
        }
    }

    pub fn position(&self, id: TrackId) -> Option<usize> {
        self.ids.iter().position(|&track| track == id)
    }

    pub fn insert(&mut self, position: usize, id: TrackId) {
        let position = position.min(self.ids.len());
        self.ids.insert(position, id);
    }

    pub fn splice_at(&mut self, position: usize, ids: impl IntoIterator<Item = TrackId>) {
        let position = position.min(self.ids.len());
        self.ids.splice(position..position, ids);
    }

    pub fn move_track(&mut self, track: TrackId, position: usize) -> Option<(usize, usize)> {
        let from = self.position(track)?;
        let to = position.min(self.ids.len() - 1);
        if from == to {
            return None;
        }
        self.ids.remove(from);
        self.ids.insert(to, track);
        Some((from, to))
    }

    /// Computes the final 0-based index in this order when moving `track` to `gap`.
    ///
    /// - `self`: the current display order of file tracks, from top to bottom.
    /// - `track`: the stable ID of the track being dragged.
    /// - `gap`: the boundary slot (`0..=self.ids.len()`) the pointer targets:
    ///
    /// ```text
    /// gap 0  ─────────────  (above ids[0])
    ///        ids[0]
    /// gap 1  ─────────────  (between ids[0] and ids[1])
    ///        ids[1]
    /// gap 2  ─────────────  (below ids[1])
    /// ```
    ///
    /// Returns `None` if `track` is not in this order, or if `gap` is directly above or below
    /// `track` (where dropping would not change the order). Otherwise returns the destination index
    /// to pass as `position` in [`crate::message::TrackAction::MoveTrack`].
    pub fn reorder_destination(&self, track: TrackId, gap: usize) -> Option<usize> {
        let from = self.position(track)?;
        let gap = gap.min(self.ids.len());
        if gap == from || gap == from + 1 {
            None
        } else if gap < from {
            Some(gap)
        } else {
            Some(gap - 1)
        }
    }

    pub fn neighbor(&self, id: TrackId) -> Option<TrackId> {
        let position = self.position(id)?;
        self.ids
            .get(position + 1)
            .or_else(|| position.checked_sub(1).map(|previous| &self.ids[previous]))
            .copied()
    }

    pub fn sync(&mut self, registry: &TrackRegistry) {
        self.ids.retain(|&id| registry.contains(id));
        for entry in &registry.entries {
            if !self.ids.contains(&entry.id) {
                self.ids.push(entry.id);
            }
        }
    }
}

pub struct PanelSpec {
    pub title: &'static str,
    pub gui_description: Option<&'static str>,
    pub tui_description: Option<&'static str>,
}

impl PanelSpec {
    pub const SIDEBAR: Self = panel_spec! {
        title: "Sidebar",
        gui_description: "Toggle the sidebar.",
    };
}

layout_areas! {
    Cytoband {
        title: "Cytoband",
        //description: "",
    }
    Coordinate {
        title: "Coordinates",
        gui_description: "All coordinates in tgv are 1-based, fully closed.",
    }
    Coverage(TrackId) {
        title: "Coverage",
        gui_description: "Coverage is calculated from the alignment track.",
    }
    Alignment(TrackId) {
        title: "Alignment track",
        gui_description: "Right-click for alignment track display options. See the supported formats documentation.",
    }
    Divider(FocusTarget) {
        panel: None,
    }
    Sequence {
        title: "Reference sequence",
        gui_description: "The reference sequence comes from the UCSC Genome Browser or a user-provided file.",
    }
    GeneTrack {
        title: "Reference genome features",
        gui_description: "Reference genome tracks come from the UCSC Genome Browser.",
    }
    Console {
        title: "Command line",
        gui_description: "See the command mode and search mode documentation for details.",
    }
    Error {
        title: "Message line",
       // description: "Hovering describes the read, base, gene, variant, or feature under the pointer in the message line.",
    }
    Variant(TrackId) {
        title: "Variant track",
        gui_description: "See the supported formats documentation.",
    }
    Bed(TrackId) {
        title: "BED track",
    }
    Fill {
        panel: None,
    }
}

impl AreaType {
    pub fn for_tracks(
        reference: &Reference,
        track_registry: &TrackRegistry,
        track_order: &TrackOrder,
    ) -> Vec<AreaType> {
        let mut areas = vec![];
        if reference.needs_track() {
            areas.push(AreaType::Cytoband);
        }

        areas.push(AreaType::Coordinate);

        let mut has_alignment = false;
        for &id in &track_order.ids {
            match track_registry.get(id).repository_index {
                RepositoryFileIndex::Alignment(_) => {
                    areas.push(AreaType::Coverage(id));
                    areas.push(AreaType::Alignment(id));
                    has_alignment = true;
                }
                RepositoryFileIndex::Variant(_) => areas.push(AreaType::Variant(id)),
                RepositoryFileIndex::Bed(_) => areas.push(AreaType::Bed(id)),
                RepositoryFileIndex::Wig(_) => {}
            }
            areas.push(AreaType::Divider(FocusTarget::Track(id)));
        }

        if !has_alignment {
            areas.push(AreaType::Fill);
        }
        if reference.needs_sequence() {
            areas.push(AreaType::Sequence);
        }
        if reference.needs_track() {
            areas.push(AreaType::GeneTrack);
            areas.push(AreaType::Divider(FocusTarget::Reference));
        }

        areas.push(AreaType::Console);
        areas.push(AreaType::Error);
        areas
    }
}

impl AreaType {
    pub fn track_id(&self) -> Option<TrackId> {
        match self {
            AreaType::Coverage(id)
            | AreaType::Alignment(id)
            | AreaType::Variant(id)
            | AreaType::Bed(id) => Some(*id),
            _ => None,
        }
    }

    pub fn focus_target(&self) -> Option<FocusTarget> {
        if let Some(id) = self.track_id() {
            Some(FocusTarget::Track(id))
        } else if matches!(self, AreaType::Sequence | AreaType::GeneTrack) {
            Some(FocusTarget::Reference)
        } else {
            None
        }
    }

    pub fn rows_target(&self) -> Option<FocusTarget> {
        match self {
            AreaType::Alignment(id) | AreaType::Variant(id) | AreaType::Bed(id) => {
                Some(FocusTarget::Track(*id))
            }
            AreaType::GeneTrack => Some(FocusTarget::Reference),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderEvent {
    Area(AreaType),
    Sidebar,
    AllTracks,
    All,
}

#[cfg(test)]
mod tests {
    use super::*;
    use gv_core::settings::FilePath;
    use rstest::rstest;

    #[rstest]
    #[case::first_above_self(&[10, 20, 30], 10, 0, None)]
    #[case::first_below_self(&[10, 20, 30], 10, 1, None)]
    #[case::first_between_second_and_third(&[10, 20, 30], 10, 2, Some(1))]
    #[case::first_to_end(&[10, 20, 30], 10, 3, Some(2))]
    #[case::first_clamped_past_end(&[10, 20, 30], 10, 9, Some(2))]
    #[case::middle_to_top(&[10, 20, 30], 20, 0, Some(0))]
    #[case::middle_above_self(&[10, 20, 30], 20, 1, None)]
    #[case::middle_below_self(&[10, 20, 30], 20, 2, None)]
    #[case::middle_to_end(&[10, 20, 30], 20, 3, Some(2))]
    #[case::last_to_top(&[10, 20, 30], 30, 0, Some(0))]
    #[case::last_between_first_and_second(&[10, 20, 30], 30, 1, Some(1))]
    #[case::last_above_self(&[10, 20, 30], 30, 2, None)]
    #[case::last_below_self(&[10, 20, 30], 30, 3, None)]
    #[case::single_track_top(&[10], 10, 0, None)]
    #[case::single_track_bottom(&[10], 10, 1, None)]
    #[case::unknown_track(&[10, 20], 99, 0, None)]
    #[case::empty(&[], 10, 0, None)]
    fn reorder_destination_maps_gaps(
        #[case] ids: &[TrackId],
        #[case] track: TrackId,
        #[case] gap: usize,
        #[case] expected: Option<usize>,
    ) {
        let order = TrackOrder::from(ids.to_vec());
        assert_eq!(order.reorder_destination(track, gap), expected);
    }

    #[rstest]
    #[case::first_to_middle(10, 1, Some((0, 1)), vec![20, 10, 30])]
    #[case::first_to_end(10, 2, Some((0, 2)), vec![20, 30, 10])]
    #[case::clamped_past_end(10, 9, Some((0, 2)), vec![20, 30, 10])]
    #[case::last_to_top(30, 0, Some((2, 0)), vec![30, 10, 20])]
    #[case::same_position(20, 1, None, vec![10, 20, 30])]
    #[case::unknown_track(99, 0, None, vec![10, 20, 30])]
    fn move_track_updates_order(
        #[case] track: TrackId,
        #[case] position: usize,
        #[case] expected_move: Option<(usize, usize)>,
        #[case] expected_ids: Vec<TrackId>,
    ) {
        let mut order = TrackOrder::from(vec![10, 20, 30]);
        assert_eq!(order.move_track(track, position), expected_move);
        assert_eq!(order.ids, expected_ids);
    }

    #[rstest]
    #[case::first_picks_next(&[10, 20, 30], 10, Some(20))]
    #[case::middle_picks_next(&[10, 20, 30], 20, Some(30))]
    #[case::last_picks_previous(&[10, 20, 30], 30, Some(20))]
    #[case::only_track(&[10], 10, None)]
    #[case::unknown_track(&[10, 20], 99, None)]
    fn neighbor_picks_fallback_focus(
        #[case] ids: &[TrackId],
        #[case] track: TrackId,
        #[case] expected: Option<TrackId>,
    ) {
        let order = TrackOrder::from(ids.to_vec());
        assert_eq!(order.neighbor(track), expected);
    }

    #[test]
    fn sync_keeps_existing_order_and_appends_new_tracks() {
        let mut registry = TrackRegistry::default();
        let a = registry.push(
            RepositoryFileIndex::Bed(0),
            FilePath::BedPath("a.bed".into()),
        );
        let b = registry.push(
            RepositoryFileIndex::Bed(1),
            FilePath::BedPath("b.bed".into()),
        );
        let c = registry.push(
            RepositoryFileIndex::Bed(2),
            FilePath::BedPath("c.bed".into()),
        );
        let mut order = TrackOrder::from(vec![c, a, b]);

        registry.remove(a);
        let d = registry.push(
            RepositoryFileIndex::Bed(2),
            FilePath::BedPath("d.bed".into()),
        );
        order.sync(&registry);

        assert_eq!(order.ids, vec![c, b, d]);
    }
}
