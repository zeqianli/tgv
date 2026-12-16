use crate::{
    bindings::{Command, Contig, Search},
    keys::{Key, KeyCode, Mode, PendingKeys},
    message::{Action, InputAction, Movement, NavigationAction},
    suggestions::CommandSuggestions,
    viewer::Scene,
};
use gv_core::prelude::*;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum InputMode {
    Editing(Mode),
    Command(Mode),
    Search(Mode),
    ContigList(Mode),
}

impl From<Mode> for InputMode {
    fn from(mode: Mode) -> Self {
        Self::Editing(mode)
    }
}

#[derive(Debug, Clone)]
pub struct KeyboardState {
    pub mode: InputMode,
    pub pending: PendingKeys,
    pub command: String,
    pub command_cursor: usize,
    pub suggestions: CommandSuggestions,

    pub contig_list_cursor: usize,
}

impl Default for KeyboardState {
    fn default() -> Self {
        Self {
            mode: InputMode::Editing(Mode::Normal),
            pending: PendingKeys::default(),
            command: "".to_string(),
            command_cursor: 0,
            suggestions: CommandSuggestions::default(),

            contig_list_cursor: 0,
        }
    }
}

impl KeyboardState {
    pub fn shown_mode(&self) -> Mode {
        match self.mode {
            InputMode::Editing(mode)
            | InputMode::Command(mode)
            | InputMode::Search(mode)
            | InputMode::ContigList(mode) => mode,
        }
    }

    pub fn leave_insert_mode(&mut self, track: TrackId) {
        if self.shown_mode() != Mode::Insert(track) {
            return;
        }
        self.mode = match self.mode {
            InputMode::Editing(_) => {
                self.pending.clear();
                InputMode::Editing(Mode::Normal)
            }
            InputMode::Command(_) => InputMode::Command(Mode::Normal),
            InputMode::Search(_) => InputMode::Search(Mode::Normal),
            InputMode::ContigList(_) => InputMode::ContigList(Mode::Normal),
        };
    }

    pub fn set_mode(&mut self, mode: InputMode) {
        self.mode = mode;
        self.sync_suggestions();
    }

    pub fn prefill_command(&mut self, command: String) {
        self.clear();
        self.mode = InputMode::Command(self.shown_mode());
        self.command_cursor = command.len();
        self.command = command;
        self.sync_suggestions();
    }

    fn sync_suggestions(&mut self) {
        if matches!(self.mode, InputMode::Command(_)) {
            self.suggestions = CommandSuggestions::for_input(&self.command);
        } else {
            self.suggestions.clear();
        }
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.command.clear();

        self.command_cursor = 0;
        self.suggestions.clear();
        self.contig_list_cursor = 0;
    }
}

impl KeyboardState {
    pub fn handle_paste(&mut self, text: &str) -> Vec<Action> {
        match self.mode {
            InputMode::Command(_) | InputMode::Search(_) => {
                let text: String = text.chars().filter(|c| !matches!(c, '\n' | '\r')).collect();
                self.command.insert_str(self.command_cursor, &text);
                self.command_cursor += text.len();
                self.sync_suggestions();
                vec![Action::Input(InputAction::CommandChanged)]
            }
            InputMode::ContigList(_) | InputMode::Editing(_) => Vec::new(),
        }
    }

    fn handle_contig_list(
        &mut self,
        key_event: Key,
        state: &State,
    ) -> Result<Vec<Action>, crate::Error> {
        let Some(binding) = Contig::lookup(&[key_event.code.into()]) else {
            return Ok(Vec::new());
        };
        let len = state.contig_header.contigs.len();
        let cursor = self.contig_list_cursor;
        let index = match binding {
            Contig::Jump if len == 0 => return Ok(Vec::new()),
            Contig::Jump | Contig::Cancel => {
                let mut actions = vec![
                    InputAction::SwitchInputMode(self.shown_mode().into()).into(),
                    InputAction::SwitchScene(Scene::Main).into(),
                ];
                if binding == Contig::Jump {
                    actions.push(Movement::ContigIndex(self.contig_list_cursor).into());
                }
                return Ok(actions);
            }
            Contig::Next => cursor.saturating_add(1),
            Contig::Previous => cursor.saturating_sub(1),
            Contig::PageDown(n) => cursor.saturating_add(n),
            Contig::PageUp(n) => cursor.saturating_sub(n),
        }
        .min(len.saturating_sub(1));
        Ok(vec![Action::Navigate(NavigationAction::SelectContig(
            index,
        ))])
    }

    fn leave_line(&self) -> Vec<Action> {
        vec![
            InputAction::ClearAllKeyRegisters.into(),
            InputAction::SwitchInputMode(self.shown_mode().into()).into(),
        ]
    }

    /// Edit the command line, shared by command and search mode. Enter submits the line to
    /// `submit`.
    fn submit_line(&self, submit: fn(&str) -> Result<Vec<Action>, crate::Error>) -> Vec<Action> {
        let mut actions = self.leave_line();
        match submit(&self.command) {
            Ok(submitted) => actions.extend(submitted),
            Err(error) => actions.push(Action::message(error.to_string())),
        }
        actions
    }

    fn accept_suggestion(&mut self) -> Vec<Action> {
        if let Some(text) = self.suggestions.completion_text() {
            self.command = text;
            self.command_cursor = self.command.len();
            self.sync_suggestions();
        }
        vec![InputAction::CommandChanged.into()]
    }

    fn submit_command(&mut self) -> Vec<Action> {
        if let Some(selected) = self.suggestions.selected_item() {
            let spec = selected.command.spec();
            if !spec.matches(self.command.trim()) || spec.requires_argument() {
                return self.accept_suggestion();
            }
        }
        self.submit_line(crate::command::parse)
    }

    fn cancel_command(&mut self) -> Vec<Action> {
        if !self.suggestions.is_empty() {
            self.suggestions.clear();
            return vec![InputAction::CommandChanged.into()];
        }
        self.leave_line()
    }

    fn move_left(&mut self, backspace: bool) -> Vec<Action> {
        if let Some(c) = self.command[..self.command_cursor].chars().next_back() {
            self.command_cursor -= c.len_utf8();
            if backspace {
                self.command.remove(self.command_cursor);
                self.sync_suggestions();
            }
        }
        vec![InputAction::CommandChanged.into()]
    }

    fn move_right(&mut self) -> Vec<Action> {
        if let Some(c) = self.command[self.command_cursor..].chars().next() {
            self.command_cursor += c.len_utf8();
        }
        vec![InputAction::CommandChanged.into()]
    }

    fn type_character(&mut self, key: Key) -> Result<Vec<Action>, crate::Error> {
        let KeyCode::Char(c) = key.code else {
            return Err(crate::Error::InvalidCommandKey(key));
        };
        self.command.insert(self.command_cursor, c);
        self.command_cursor += c.len_utf8();
        self.sync_suggestions();
        Ok(vec![InputAction::CommandChanged.into()])
    }

    pub fn handle_key_event(
        &mut self,
        key_event: Key,
        state: &State,
    ) -> Result<Vec<Action>, crate::Error> {
        Ok(match self.mode {
            InputMode::Editing(mode) => self.pending.push(key_event, mode),
            InputMode::Command(_) => match (key_event.code, key_event.modifiers.control) {
                (KeyCode::Down, false) | (KeyCode::Char('n'), true) => {
                    self.suggestions.select_next();
                    Ok(vec![InputAction::CommandChanged.into()])
                }
                (KeyCode::Up, false) | (KeyCode::Char('p'), true) => {
                    self.suggestions.select_previous();
                    Ok(vec![InputAction::CommandChanged.into()])
                }
                (KeyCode::Tab, false) => Ok(self.accept_suggestion()),
                _ => match Command::lookup(&[key_event.code.into()]) {
                    Some(Command::Submit) => Ok(self.submit_command()),
                    Some(Command::Cancel) => Ok(self.cancel_command()),
                    Some(Command::Backspace) => Ok(self.move_left(true)),
                    Some(Command::Left) => Ok(self.move_left(false)),
                    Some(Command::Right) => Ok(self.move_right()),
                    None => self.type_character(key_event),
                },
            },
            InputMode::Search(_) => match Search::lookup(&[key_event.code.into()]) {
                Some(Search::Submit) => Ok(self.submit_line(crate::search::parse)),
                Some(Search::Cancel) => Ok(self.leave_line()),
                Some(Search::Backspace) => Ok(self.move_left(true)),
                Some(Search::Left) => Ok(self.move_left(false)),
                Some(Search::Right) => Ok(self.move_right()),
                None => self.type_character(key_event),
            },
            InputMode::ContigList(_) => self.handle_contig_list(key_event, state),
            // KeyRegisterType::ContigListCommand => {
            //     self.contig_list_command.handle_key_event(key_event)
            // }
        }
        .unwrap_or_else(|e| {
            vec![
                Action::Input(InputAction::ClearAllKeyRegisters),
                Action::message(format!("{}", e)),
            ]
        }))
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use gv_core::contig_header::Contig;

    pub(crate) fn state(contigs: usize) -> State {
        let mut header = ContigHeader::new(Reference::NoReference);
        header.contigs = (1..=contigs)
            .map(|index| Contig::new(&format!("chr{index}"), Some(100)))
            .collect();
        State::new(Reference::NoReference, header).unwrap()
    }

    pub(crate) fn keyboard(mode: InputMode, command: &str, command_cursor: usize) -> KeyboardState {
        let mut keyboard = KeyboardState {
            mode,
            command: command.to_string(),
            command_cursor,
            ..KeyboardState::default()
        };
        keyboard.sync_suggestions();
        keyboard
    }

    pub(crate) fn press(
        keyboard: &mut KeyboardState,
        state: &State,
        codes: &[KeyCode],
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        for code in codes {
            actions = keyboard.handle_key_event(Key::from(*code), state).unwrap();
        }
        actions
    }

    pub(crate) fn type_text(text: &str) -> Vec<KeyCode> {
        text.chars().map(KeyCode::Char).collect()
    }

    pub(super) fn changed() -> Action {
        Action::Input(InputAction::CommandChanged)
    }

    pub(super) fn clear_all() -> Action {
        Action::Input(InputAction::ClearAllKeyRegisters)
    }

    pub(super) fn switch(mode: InputMode) -> Action {
        Action::Input(InputAction::SwitchInputMode(mode))
    }

    pub(crate) fn submit_example(
        state: &State,
        origin: Mode,
        example: &str,
        expected: Vec<Action>,
    ) {
        let mut input = keyboard(origin.into(), "", 0);
        let mut chars = example.chars();
        let prefix = chars.next().unwrap();
        let mode = match prefix {
            ':' => InputMode::Command(origin),
            '/' => InputMode::Search(origin),
            _ => panic!("{example:?}"),
        };
        assert_eq!(
            press(&mut input, state, &[KeyCode::Char(prefix)]),
            [clear_all(), switch(mode)],
            "{example}"
        );
        input.mode = mode;
        let text = chars.as_str();
        for code in type_text(text) {
            assert_eq!(press(&mut input, state, &[code]), [changed()], "{example}");
        }
        assert_eq!(input.command, text, "{example}");
        assert_eq!(input.command_cursor, text.len(), "{example}");
        let actions = press(&mut input, state, &[KeyCode::Enter]);
        let mut submitted = vec![clear_all(), switch(origin.into())];
        submitted.extend(expected);
        assert_eq!(actions, submitted, "{example}");
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::message::SessionAction;
    use rstest::rstest;

    fn select(index: usize) -> Action {
        Action::Navigate(NavigationAction::SelectContig(index))
    }

    #[rstest]
    #[case::editing(InputMode::Editing(Mode::Insert(1)), Mode::Insert(1))]
    #[case::command(InputMode::Command(Mode::Normal), Mode::Normal)]
    #[case::search(InputMode::Search(Mode::Insert(2)), Mode::Insert(2))]
    #[case::contig_list(InputMode::ContigList(Mode::Normal), Mode::Normal)]
    fn shown_mode(#[case] mode: InputMode, #[case] expected: Mode) {
        assert_eq!(keyboard(mode, "", 0).shown_mode(), expected);
    }

    #[rstest]
    #[case::editing(InputMode::Editing(Mode::Insert(1)), InputMode::Editing(Mode::Normal))]
    #[case::command(InputMode::Command(Mode::Insert(1)), InputMode::Command(Mode::Normal))]
    #[case::search(InputMode::Search(Mode::Insert(1)), InputMode::Search(Mode::Normal))]
    #[case::contig_list(
        InputMode::ContigList(Mode::Insert(1)),
        InputMode::ContigList(Mode::Normal)
    )]
    #[case::other_track(
        InputMode::Editing(Mode::Insert(2)),
        InputMode::Editing(Mode::Insert(2))
    )]
    #[case::normal_mode(InputMode::Editing(Mode::Normal), InputMode::Editing(Mode::Normal))]
    fn leave_insert_mode(#[case] mode: InputMode, #[case] expected: InputMode) {
        let mut keyboard = keyboard(mode, "", 0);
        keyboard.leave_insert_mode(1);
        assert_eq!(keyboard.mode, expected);
    }

    #[test]
    fn leave_insert_mode_clears_pending_keys() {
        let mut keyboard = keyboard(InputMode::Editing(Mode::Insert(1)), "", 0);
        press(&mut keyboard, &state(0), &[KeyCode::Char('3')]);
        assert!(!keyboard.pending.is_empty());
        keyboard.leave_insert_mode(1);
        assert!(keyboard.pending.is_empty());
    }

    #[test]
    fn clear_resets_the_typed_state() {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "abc", 2);
        keyboard.contig_list_cursor = 4;
        keyboard.clear();
        assert_eq!(keyboard.command, "");
        assert_eq!(keyboard.command_cursor, 0);
        assert_eq!(keyboard.contig_list_cursor, 0);
        assert_eq!(keyboard.mode, InputMode::Command(Mode::Normal));
    }

    #[rstest]
    #[case::typing("", 0, type_text("abc"), "abc", 3)]
    #[case::insert_in_the_middle("ac", 1, type_text("b"), "abc", 2)]
    #[case::backspace("abc", 3, vec![KeyCode::Backspace], "ab", 2)]
    #[case::backspace_in_the_middle("abc", 2, vec![KeyCode::Backspace], "ac", 1)]
    #[case::backspace_at_the_start("abc", 0, vec![KeyCode::Backspace], "abc", 0)]
    #[case::left("abc", 3, vec![KeyCode::Left, KeyCode::Left], "abc", 1)]
    #[case::left_at_the_start("abc", 0, vec![KeyCode::Left], "abc", 0)]
    #[case::right("abc", 1, vec![KeyCode::Right], "abc", 2)]
    #[case::right_at_the_end("abc", 3, vec![KeyCode::Right], "abc", 3)]
    fn command_line_editing(
        #[case] command: &str,
        #[case] cursor: usize,
        #[case] codes: Vec<KeyCode>,
        #[case] expected_command: &str,
        #[case] expected_cursor: usize,
    ) {
        for mode in [
            InputMode::Command(Mode::Normal),
            InputMode::Search(Mode::Normal),
        ] {
            let mut keyboard = keyboard(mode, command, cursor);
            assert_eq!(press(&mut keyboard, &state(0), &codes), vec![changed()]);
            assert_eq!(keyboard.command, expected_command);
            assert_eq!(keyboard.command_cursor, expected_cursor);
        }
    }

    #[test]
    fn an_invalid_command_line_key_clears_and_reports() {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "ab", 2);
        let actions = press(&mut keyboard, &state(0), &[KeyCode::PageDown]);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0], clear_all());
        assert!(matches!(actions[1], Action::Message(_)));
    }

    #[rstest]
    #[case::quit(
        InputMode::Command(Mode::Normal),
        "q",
        vec![
            clear_all(),
            switch(InputMode::Editing(Mode::Normal)),
            Action::Session(SessionAction::Quit),
        ]
    )]
    #[case::keeps_insert_mode(
        InputMode::Command(Mode::Insert(1)),
        "q",
        vec![
            clear_all(),
            switch(InputMode::Editing(Mode::Insert(1))),
            Action::Session(SessionAction::Quit),
        ]
    )]
    #[case::contig_list(
        InputMode::Command(Mode::Normal),
        " ls ",
        vec![
            clear_all(),
            switch(InputMode::Editing(Mode::Normal)),
            Action::Input(InputAction::OpenContigList),
        ]
    )]
    #[case::contig_list_from_insert(
        InputMode::Command(Mode::Insert(1)),
        "ls",
        vec![
            clear_all(),
            switch(InputMode::Editing(Mode::Insert(1))),
            Action::Input(InputAction::OpenContigList),
        ]
    )]
    #[case::search_for_ls(
        InputMode::Search(Mode::Normal),
        "ls",
        vec![
            clear_all(),
            switch(InputMode::Editing(Mode::Normal)),
            Action::Navigate(NavigationAction::Move(Movement::Gene("ls".to_string()))),
        ]
    )]
    fn enter_submits_the_command_line(
        #[case] mode: InputMode,
        #[case] command: &str,
        #[case] expected: Vec<Action>,
    ) {
        let mut keyboard = keyboard(mode, command, command.len());
        assert_eq!(press(&mut keyboard, &state(0), &[KeyCode::Enter]), expected);
    }

    #[test]
    fn enter_reports_an_unknown_command() {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "nonsense", 8);
        let actions = press(&mut keyboard, &state(0), &[KeyCode::Enter]);
        assert_eq!(actions.len(), 3);
        assert!(matches!(&actions[2], Action::Message(message) if message.contains("nonsense")));
        assert_eq!(
            actions[..2],
            [clear_all(), switch(InputMode::Editing(Mode::Normal))]
        );
    }

    #[rstest]
    #[case::command(InputMode::Command(Mode::Normal), InputMode::Editing(Mode::Normal))]
    #[case::search(
        InputMode::Search(Mode::Insert(1)),
        InputMode::Editing(Mode::Insert(1))
    )]
    fn esc_cancels_the_command_line(#[case] mode: InputMode, #[case] expected: InputMode) {
        let mut keyboard = keyboard(mode, "abc", 3);
        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Esc]),
            vec![clear_all(), switch(expected)]
        );
    }

    #[rstest]
    #[case::command(InputMode::Command(Mode::Normal), "ac", 1, "x\ny\r", "axyc", 3, vec![changed()])]
    #[case::search(InputMode::Search(Mode::Normal), "", 0, "chr1:100", "chr1:100", 8, vec![changed()])]
    #[case::editing(InputMode::Editing(Mode::Normal), "", 0, "abc", "", 0, vec![])]
    #[case::contig_list(InputMode::ContigList(Mode::Normal), "", 0, "abc", "", 0, vec![])]
    fn handle_paste(
        #[case] mode: InputMode,
        #[case] command: &str,
        #[case] cursor: usize,
        #[case] text: &str,
        #[case] expected_command: &str,
        #[case] expected_cursor: usize,
        #[case] expected: Vec<Action>,
    ) {
        let mut keyboard = keyboard(mode, command, cursor);
        assert_eq!(keyboard.handle_paste(text), expected);
        assert_eq!(keyboard.command, expected_command);
        assert_eq!(keyboard.command_cursor, expected_cursor);
    }

    #[rstest]
    #[case::down(0, KeyCode::Char('j'), vec![select(1)])]
    #[case::down_arrow(0, KeyCode::Down, vec![select(1)])]
    #[case::down_at_the_last(4, KeyCode::Char('j'), vec![select(4)])]
    #[case::up(2, KeyCode::Char('k'), vec![select(1)])]
    #[case::up_arrow(2, KeyCode::Up, vec![select(1)])]
    #[case::up_at_the_first(0, KeyCode::Char('k'), vec![select(0)])]
    #[case::page_down(1, KeyCode::Char('}'), vec![select(4)])]
    #[case::page_up(3, KeyCode::Char('{'), vec![select(0)])]
    #[case::other_key(1, KeyCode::Char('x'), vec![])]
    #[case::enter(
        2,
        KeyCode::Enter,
        vec![
            switch(InputMode::Editing(Mode::Insert(1))),
            Action::Input(InputAction::SwitchScene(Scene::Main)),
            Movement::ContigIndex(2).into(),
        ]
    )]
    #[case::esc(
        2,
        KeyCode::Esc,
        vec![
            switch(InputMode::Editing(Mode::Insert(1))),
            Action::Input(InputAction::SwitchScene(Scene::Main)),
        ]
    )]
    fn contig_list(#[case] cursor: usize, #[case] code: KeyCode, #[case] expected: Vec<Action>) {
        let mut keyboard = keyboard(InputMode::ContigList(Mode::Insert(1)), "", 0);
        keyboard.contig_list_cursor = cursor;
        assert_eq!(press(&mut keyboard, &state(5), &[code]), expected);
    }

    #[rstest]
    #[case::enter(KeyCode::Enter, vec![])]
    #[case::down(KeyCode::Char('j'), vec![select(0)])]
    #[case::page_down(KeyCode::Char('}'), vec![select(0)])]
    fn contig_list_without_contigs(#[case] code: KeyCode, #[case] expected: Vec<Action>) {
        let mut keyboard = keyboard(InputMode::ContigList(Mode::Normal), "", 0);
        assert_eq!(press(&mut keyboard, &state(0), &[code]), expected);
    }

    #[rstest]
    #[case::down(Key::from(KeyCode::Down), 1)]
    #[case::ctrl_n(Key::new(KeyCode::Char('n'), crate::keys::KeyModifiers::CONTROL), 1)]
    #[case::up_wraps(Key::from(KeyCode::Up), crate::command::Command::ALL.len() - 1)]
    #[case::ctrl_p_wraps(
        Key::new(KeyCode::Char('p'), crate::keys::KeyModifiers::CONTROL),
        crate::command::Command::ALL.len() - 1
    )]
    fn command_suggestion_navigation(#[case] key: Key, #[case] expected_selected: usize) {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "", 0);
        let actions = keyboard.handle_key_event(key, &state(0)).unwrap();
        assert_eq!(actions, vec![changed()]);
        assert_eq!(keyboard.suggestions.selected, expected_selected);
        assert_eq!(keyboard.command, "");
    }

    #[rstest]
    #[case::tab_completes_selected("", vec![KeyCode::Down, KeyCode::Tab], "q!", false)]
    #[case::tab_appends_space_for_required_arg("op", vec![KeyCode::Tab], "open ", true)]
    #[case::enter_populates_on_empty("", vec![KeyCode::Enter], "q", false)]
    #[case::enter_populates_partial("p", vec![KeyCode::Enter], "paired", false)]
    #[case::enter_populates_different_selected("w", vec![KeyCode::Down, KeyCode::Enter], "wq", false)]
    #[case::enter_populates_required_arg("change-reference", vec![KeyCode::Enter], "change-reference ", true)]
    fn suggestion_completion_populates_without_submitting(
        #[case] initial: &str,
        #[case] codes: Vec<KeyCode>,
        #[case] expected_command: &str,
        #[case] expected_empty_suggestions: bool,
    ) {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), initial, initial.len());
        assert_eq!(press(&mut keyboard, &state(0), &codes), vec![changed()]);
        assert_eq!(keyboard.mode, InputMode::Command(Mode::Normal));
        assert_eq!(keyboard.command, expected_command);
        assert_eq!(keyboard.command_cursor, expected_command.len());
        assert_eq!(keyboard.suggestions.is_empty(), expected_empty_suggestions);
    }

    #[test]
    fn enter_submits_after_populating_a_suggestion() {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "w", 1);
        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Down, KeyCode::Enter]),
            vec![changed()]
        );
        assert_eq!(keyboard.command, "wq");
        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Enter]),
            vec![
                clear_all(),
                switch(InputMode::Editing(Mode::Normal)),
                Action::Session(SessionAction::WriteAndQuit(None)),
            ]
        );
    }

    #[test]
    fn esc_hides_suggestions_before_leaving_command_mode() {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "w", 1);
        assert!(!keyboard.suggestions.is_empty());

        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Esc]),
            vec![changed()]
        );
        assert_eq!(keyboard.mode, InputMode::Command(Mode::Normal));
        assert_eq!(keyboard.command, "w");
        assert_eq!(keyboard.command_cursor, 1);
        assert!(keyboard.suggestions.is_empty());

        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Esc]),
            vec![clear_all(), switch(InputMode::Editing(Mode::Normal))]
        );
    }

    #[test]
    fn typing_after_esc_reopens_matching_suggestions() {
        let mut keyboard = keyboard(InputMode::Command(Mode::Normal), "w", 1);
        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Esc]),
            vec![changed()]
        );
        assert!(keyboard.suggestions.is_empty());

        assert_eq!(
            press(&mut keyboard, &state(0), &[KeyCode::Char('q')]),
            vec![changed()]
        );
        assert_eq!(keyboard.command, "wq");
        assert_eq!(
            keyboard.suggestions.selected_item().map(|item| item.command),
            Some(crate::command::Command::WriteAndQuit)
        );
    }

    #[test]
    fn mode_transitions_and_prefill_sync_suggestions() {
        let mut keyboard = KeyboardState::default();
        assert!(keyboard.suggestions.is_empty());

        keyboard.set_mode(InputMode::Command(Mode::Normal));
        assert_eq!(
            keyboard.suggestions.items.len(),
            crate::command::Command::ALL.len()
        );

        keyboard.set_mode(InputMode::Search(Mode::Normal));
        assert!(keyboard.suggestions.is_empty());

        keyboard.prefill_command("change-reference ".to_string());
        assert_eq!(keyboard.mode, InputMode::Command(Mode::Normal));
        assert_eq!(keyboard.command, "change-reference ");
        assert!(keyboard.suggestions.is_empty());

        keyboard.prefill_command("w".to_string());
        assert_eq!(
            keyboard.suggestions.selected_item().map(|item| item.command),
            Some(crate::command::Command::Write)
        );
    }
}
