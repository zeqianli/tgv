use crate::command::{Command, CommandSpec};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestion {
    pub command: Command,
    pub label: String,
    pub description: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestionWindow<'a> {
    pub rows: &'a [CommandSuggestion],
    pub selected: usize,
    pub label_width: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CommandSuggestions {
    pub items: Vec<CommandSuggestion>,
    pub selected: usize,
    pub scroll: usize,
}

impl CommandSuggestions {
    pub const MAX_VISIBLE: usize = 8;

    pub fn for_input(input: &str) -> Self {
        if input.contains(char::is_whitespace) {
            return Self::default();
        }
        let query = input.trim();
        let mut ranked: Vec<(u8, usize, CommandSuggestion)> = Command::ALL
            .iter()
            .enumerate()
            .filter_map(|(order, &command)| {
                let spec = command.spec();
                let rank = match_rank(&spec, query)?;
                Some((
                    rank,
                    order,
                    CommandSuggestion {
                        command,
                        label: format!(":{}", spec.name),
                        description: spec.description,
                    },
                ))
            })
            .collect();
        ranked.sort_by_key(|(rank, order, _)| (*rank, *order));
        Self {
            items: ranked.into_iter().map(|(_, _, item)| item).collect(),
            selected: 0,
            scroll: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.selected = 0;
        self.scroll = 0;
    }

    pub fn selected_item(&self) -> Option<&CommandSuggestion> {
        self.items.get(self.selected)
    }

    pub fn select_next(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.items.len();
        self.sync_scroll(Self::MAX_VISIBLE);
    }

    pub fn select_previous(&mut self) {
        if self.items.is_empty() {
            return;
        }
        self.selected = if self.selected == 0 {
            self.items.len() - 1
        } else {
            self.selected - 1
        };
        self.sync_scroll(Self::MAX_VISIBLE);
    }

    pub fn completion_text(&self) -> Option<String> {
        let spec = self.selected_item()?.command.spec();
        Some(if spec.requires_argument() {
            format!("{} ", spec.name)
        } else {
            spec.name.to_string()
        })
    }

    pub fn visible_window(&self, max_rows: usize) -> Option<SuggestionWindow<'_>> {
        let visible = max_rows.min(Self::MAX_VISIBLE).min(self.items.len());
        if visible == 0 {
            return None;
        }
        let max_scroll = self.items.len() - visible;
        let mut scroll = self.scroll.min(max_scroll);
        if self.selected < scroll {
            scroll = self.selected;
        } else if self.selected >= scroll + visible {
            scroll = self.selected + 1 - visible;
        }
        let label_width = self
            .items
            .iter()
            .map(|item| item.label.chars().count())
            .max()
            .unwrap_or(0);
        Some(SuggestionWindow {
            rows: &self.items[scroll..scroll + visible],
            selected: self.selected - scroll,
            label_width,
        })
    }

    fn sync_scroll(&mut self, max_rows: usize) {
        let visible = max_rows.min(self.items.len());
        if visible == 0 {
            self.scroll = 0;
            return;
        }
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + visible {
            self.scroll = self.selected + 1 - visible;
        }
        self.scroll = self.scroll.min(self.items.len() - visible);
    }
}

fn match_rank(spec: &CommandSpec, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let query_lower = query.to_ascii_lowercase();
    let mut best: Option<u8> = None;
    for name in spec.names() {
        let name_lower = name.to_ascii_lowercase();
        let rank = if name_lower == query_lower {
            Some(0)
        } else if name_lower.starts_with(&query_lower) {
            Some(1)
        } else if name_lower.contains(&query_lower) {
            Some(2)
        } else {
            None
        };
        if let Some(rank) = rank {
            best = Some(best.map_or(rank, |current| current.min(rank)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn empty_input_lists_all_commands_with_bare_names() {
        let suggestions = CommandSuggestions::for_input("");
        assert_eq!(suggestions.items.len(), Command::ALL.len());
        assert_eq!(suggestions.selected, 0);
        assert_eq!(suggestions.scroll, 0);
        for (item, &command) in suggestions.items.iter().zip(Command::ALL) {
            let spec = command.spec();
            assert_eq!(item.command, command);
            assert_eq!(item.label, format!(":{}", spec.name));
            assert_eq!(item.description, spec.description);
        }
    }

    #[rstest]
    #[case::exact_then_prefix_then_substring(
        "w",
        vec![Command::Write, Command::WriteAndQuit, Command::SaveSession, Command::New]
    )]
    #[case::quit_variants("q", vec![Command::Quit, Command::ForceQuit, Command::WriteAndQuit])]
    #[case::substring_match("ref", vec![Command::ChangeReference, Command::ForceChangeReference])]
    #[case::case_insensitive_alias(
        "E",
        vec![
            Command::Open,
            Command::ChangeReference,
            Command::ForceChangeReference,
            Command::Paired,
            Command::Clear,
            Command::New,
        ]
    )]
    #[case::single_match("open", vec![Command::Open])]
    #[case::no_match("nonsense", vec![])]
    #[case::trailing_space_hides("change-reference ", vec![])]
    #[case::arguments_hide("open reads.bam", vec![])]
    #[case::leading_space_hides(" q", vec![])]
    fn for_input_filters_and_ranks(#[case] input: &str, #[case] expected: Vec<Command>) {
        let suggestions = CommandSuggestions::for_input(input);
        let actual: Vec<Command> = suggestions.items.iter().map(|item| item.command).collect();
        assert_eq!(actual, expected);
        assert_eq!(suggestions.selected, 0);
        assert_eq!(suggestions.scroll, 0);
    }

    #[test]
    fn selection_wraps_and_updates_scroll() {
        let mut suggestions = CommandSuggestions::for_input("");
        let total = suggestions.items.len();
        assert!(total > CommandSuggestions::MAX_VISIBLE);

        suggestions.select_previous();
        assert_eq!(suggestions.selected, total - 1);
        assert_eq!(suggestions.scroll, total - CommandSuggestions::MAX_VISIBLE);

        suggestions.select_next();
        assert_eq!(suggestions.selected, 0);
        assert_eq!(suggestions.scroll, 0);

        for _ in 0..CommandSuggestions::MAX_VISIBLE {
            suggestions.select_next();
        }
        assert_eq!(suggestions.selected, CommandSuggestions::MAX_VISIBLE);
        assert_eq!(suggestions.scroll, 1);

        for _ in 0..CommandSuggestions::MAX_VISIBLE {
            suggestions.select_previous();
        }
        assert_eq!(suggestions.selected, 0);
        assert_eq!(suggestions.scroll, 0);
    }

    #[test]
    fn selection_on_empty_suggestions_is_a_no_op() {
        let mut suggestions = CommandSuggestions::default();
        suggestions.select_next();
        suggestions.select_previous();
        assert_eq!(suggestions.selected, 0);
        assert_eq!(suggestions.scroll, 0);
        assert_eq!(suggestions.selected_item(), None);
        assert_eq!(suggestions.completion_text(), None);
        assert_eq!(suggestions.visible_window(8), None);
    }

    #[rstest]
    #[case::zero_height(0, 0, None)]
    #[case::top_clamped(3, 0, Some((0, 3, 0)))]
    #[case::scrolled_small_height(3, 5, Some((3, 3, 2)))]
    #[case::capped_at_max_visible(20, 0, Some((0, CommandSuggestions::MAX_VISIBLE, 0)))]
    fn visible_window_keeps_selection_in_bounds(
        #[case] max_rows: usize,
        #[case] steps_down: usize,
        #[case] expected: Option<(usize, usize, usize)>,
    ) {
        let mut suggestions = CommandSuggestions::for_input("");
        for _ in 0..steps_down {
            suggestions.select_next();
        }
        let max_label = suggestions
            .items
            .iter()
            .map(|item| item.label.chars().count())
            .max()
            .unwrap();
        let window = suggestions.visible_window(max_rows);
        match expected {
            None => assert_eq!(window, None),
            Some((start, len, selected_offset)) => {
                let window = window.expect("visible window");
                assert_eq!(window.rows.len(), len);
                assert_eq!(window.selected, selected_offset);
                assert_eq!(window.rows[0].command, suggestions.items[start].command);
                assert_eq!(
                    window.rows[window.selected].command,
                    suggestions.selected_item().unwrap().command
                );
                assert_eq!(window.label_width, max_label);
            }
        }
    }

    #[rstest]
    #[case::simple("q", Some("q"))]
    #[case::optional_arg("w", Some("w"))]
    #[case::required_paths("open", Some("open "))]
    #[case::required_paths_via_alias("e", Some("open "))]
    #[case::required_reference("change-reference", Some("change-reference "))]
    #[case::no_match("nonsense", None)]
    fn completion_text_appends_space_only_when_argument_is_required(
        #[case] input: &str,
        #[case] expected: Option<&str>,
    ) {
        let suggestions = CommandSuggestions::for_input(input);
        assert_eq!(suggestions.completion_text().as_deref(), expected);
    }
}
