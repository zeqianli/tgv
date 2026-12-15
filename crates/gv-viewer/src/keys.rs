use crate::bindings::{Insert, Normal, NormalAndInsert, starts_sequence};
use crate::keyboard::InputMode;
use crate::message::{
    Action, ColumnSpan, CursorAfter, Direction, EditAction, FocusMove, InputAction, Motion,
    NavigationAction, Operator, UpdateLayoutAction,
};
use gv_core::bed::BedEditKind;
use gv_core::message::{Scroll, WordMotion, Zoom};
use gv_core::prelude::*;

/// A key, as the grammar reads it.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum KeyCode {
    Char(char),
    Backspace,
    Delete,
    Enter,
    Esc,
    Left,
    Right,
    Up,
    Down,
    Tab,
    Home,
    End,
    PageUp,
    PageDown,
}

impl std::fmt::Display for KeyCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyCode::Char(char) => write!(f, "{char}"),
            KeyCode::PageUp => write!(f, "Page Up"),
            KeyCode::PageDown => write!(f, "Page Down"),
            code => write!(f, "{code:?}"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Hash)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

impl KeyModifiers {
    pub const NONE: Self = Self {
        shift: false,
        control: false,
        alt: false,
    };
    pub const SHIFT: Self = Self {
        shift: true,
        control: false,
        alt: false,
    };
    pub const CONTROL: Self = Self {
        shift: false,
        control: true,
        alt: false,
    };
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl Key {
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { code, modifiers }
    }
}

impl From<KeyCode> for Key {
    fn from(code: KeyCode) -> Self {
        Self::new(code, KeyModifiers::NONE)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Mode {
    Normal,
    Insert(TrackId),
}

#[derive(Debug, Default, Clone)]
pub struct PendingKeys {
    count: Option<usize>,
    prefix: Option<Key>,
    operator: Option<(Operator, Option<usize>)>,
    typed: String,
}

impl PendingKeys {
    pub fn is_empty(&self) -> bool {
        self.typed.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn push(&mut self, key: Key, mode: Mode) -> Result<Vec<Action>, crate::Error> {
        self.typed.push_str(&key_name(key));
        let result = self.interpret(key, mode);
        if !matches!(result, Ok(None)) {
            self.clear();
        }
        result.map(Option::unwrap_or_default)
    }

    fn total_count(&self) -> usize {
        let operator_count = self.operator.and_then(|(_, count)| count);
        operator_count.unwrap_or(1) * self.count.unwrap_or(1)
    }

    fn invalid(&self, mode: Mode) -> crate::Error {
        let mode = match mode {
            Mode::Normal => "normal",
            Mode::Insert(_) => "insert",
        };
        crate::Error::InvalidKeys {
            mode,
            typed: self.typed.clone(),
        }
    }

    fn interpret(&mut self, key: Key, mode: Mode) -> Result<Option<Vec<Action>>, crate::Error> {
        let plain = Key::from(key.code);
        if NormalAndInsert::lookup(&[plain]) == Some(NormalAndInsert::Cancel) {
            // As in vim, the first Esc only cancels pending input.
            let pending = self.typed.len() > key_name(key).len();
            return Ok(Some(match mode {
                Mode::Insert(_) if !pending => {
                    vec![Action::Input(InputAction::SwitchInputMode(
                        InputMode::Editing(Mode::Normal),
                    ))]
                }
                _ => Vec::new(),
            }));
        }

        let prefix = self.prefix.take();
        let stroke = if prefix.is_some() {
            plain
        } else if key.modifiers.control {
            Key::new(key.code, KeyModifiers::CONTROL)
        } else if key.code == KeyCode::Backspace && key.modifiers.shift {
            Key::new(key.code, KeyModifiers::SHIFT)
        } else {
            plain
        };
        let pair;
        let keys = if let Some(first) = prefix {
            pair = [first, stroke];
            &pair[..]
        } else {
            if starts_sequence(NormalAndInsert::ALL, stroke)
                || match mode {
                    Mode::Normal => starts_sequence(Normal::ALL, stroke),
                    Mode::Insert(_) => starts_sequence(Insert::ALL, stroke),
                }
            {
                self.prefix = Some(stroke);
                return Ok(None);
            }
            std::slice::from_ref(&stroke)
        };

        if prefix.is_none()
            && !key.modifiers.control
            && let KeyCode::Char(digit @ '0'..='9') = key.code
            && (digit != '0' || self.count.is_some())
        {
            let digit = digit.to_digit(10).expect("the key is a digit") as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            return Ok(None);
        }

        let count = self.total_count();
        let columns = count as u64;
        let without_count = self.count.is_none();
        if let Some(binding) = NormalAndInsert::lookup(keys) {
            use NormalAndInsert::*;
            let focus = |movement| Ok(Some(vec![InputAction::MoveFocus(movement).into()]));
            let word = |motion, big| self.motion(mode, Motion::Word { motion, big, count });
            let horizontal = |direction, step| {
                self.motion(
                    mode,
                    Motion::Columns {
                        direction,
                        count: columns * step,
                    },
                )
            };
            return match binding {
                Left => horizontal(Direction::Left, 1),
                FarLeft(step) => horizontal(Direction::Left, step),
                Right => horizontal(Direction::Right, 1),
                FarRight(step) => horizontal(Direction::Right, step),
                NextStart => word(WordMotion::NextStart, false),
                PreviousStart => word(WordMotion::PreviousStart, false),
                NextEnd => word(WordMotion::NextEnd, false),
                PreviousEnd => word(WordMotion::PreviousEnd, false),
                BigNextStart => word(WordMotion::NextStart, true),
                BigPreviousStart => word(WordMotion::PreviousStart, true),
                BigNextEnd => word(WordMotion::NextEnd, true),
                BigPreviousEnd => word(WordMotion::PreviousEnd, true),
                NextTrack => focus(FocusMove::Next(count)),
                PreviousTrack => focus(FocusMove::Previous(count)),
                NextWrap => focus(FocusMove::NextWrap),
                PreviousWrap => focus(FocusMove::PreviousWrap),
                First => focus(FocusMove::First),
                Last => focus(FocusMove::Last),
                _ if self.operator.is_some() => Err(self.invalid(mode)),
                ZoomIn(factor) => Ok(Some(vec![Zoom::In(factor * columns).into()])),
                ZoomOut(factor) => Ok(Some(vec![Zoom::Out(factor * columns).into()])),
                Sidebar if without_count => {
                    Ok(Some(vec![UpdateLayoutAction::ToggleSidebar.into()]))
                }
                Command | Search => Ok(Some(vec![
                    InputAction::ClearAllKeyRegisters.into(),
                    InputAction::SwitchInputMode(if binding == Command {
                        InputMode::Command(mode)
                    } else {
                        InputMode::Search(mode)
                    })
                    .into(),
                ])),
                Sidebar | Cancel => Err(self.invalid(mode)),
            };
        }
        if self.operator.is_some() {
            return Err(self.invalid(mode));
        }

        // Like undo and redo in vim, `u` and `Ctrl-r` move through the jump history in
        // normal mode, and through the edit history in insert mode.
        let action = match mode {
            Mode::Normal => match Normal::lookup(keys).ok_or_else(|| self.invalid(mode))? {
                Normal::Down => Scroll::Down(count).into(),
                Normal::PageDown(rows) => Scroll::Down(count * rows).into(),
                Normal::Up => Scroll::Up(count).into(),
                Normal::PageUp(rows) => Scroll::Up(count * rows).into(),
                Normal::Top => Scroll::Top.into(),
                Normal::Bottom => Scroll::Bottom.into(),
                Normal::Forward => Action::Navigate(NavigationAction::JumpForward),
                Normal::Back if without_count => Action::Navigate(NavigationAction::JumpBack),
                Normal::Back => return Err(self.invalid(mode)),
                entry @ (Normal::Insert | Normal::Append) => {
                    Action::Edit(EditAction::EnterInsertMode {
                        append: entry == Normal::Append,
                    })
                }
            },
            Mode::Insert(track) => {
                let Some(binding) = Insert::lookup(keys) else {
                    // Insert mode stays on one track.
                    return match Normal::lookup(keys) {
                        Some(
                            Normal::Down
                            | Normal::Up
                            | Normal::PageDown(_)
                            | Normal::PageUp(_)
                            | Normal::Top
                            | Normal::Bottom,
                        ) => Ok(Some(Vec::new())),
                        // Insert mode is already on.
                        Some(Normal::Insert | Normal::Append) => Ok(Some(Vec::new())),
                        _ => Err(self.invalid(mode)),
                    };
                };
                let edit = |edit, span, cursor, typing| EditAction::EditColumns {
                    track,
                    edit,
                    span,
                    cursor,
                    typing,
                };
                Action::Edit(match binding {
                    Insert::Undo if without_count => EditAction::Undo(track),
                    Insert::Undo => return Err(self.invalid(mode)),
                    Insert::Redo => EditAction::Redo(track),
                    Insert::Erase => {
                        self.operator = Some((Operator::Erase, self.count.take()));
                        return Ok(None);
                    }
                    Insert::Paint => edit(
                        BedEditKind::Add,
                        ColumnSpan::Right(columns),
                        CursorAfter::PastSpan,
                        true,
                    ),
                    // Shift-Backspace paints to the left, the mirror of Backspace.
                    Insert::PaintLeft => edit(
                        BedEditKind::Add,
                        ColumnSpan::Left(columns),
                        CursorAfter::SpanStart,
                        true,
                    ),
                    Insert::RemoveLeft => edit(
                        BedEditKind::Remove,
                        ColumnSpan::Left(columns),
                        CursorAfter::SpanStart,
                        true,
                    ),
                    Insert::Remove => edit(
                        BedEditKind::Remove,
                        ColumnSpan::Right(columns),
                        CursorAfter::SpanStart,
                        false,
                    ),
                    Insert::EraseLeft => edit(
                        BedEditKind::Remove,
                        ColumnSpan::Left(columns),
                        CursorAfter::SpanStart,
                        false,
                    ),
                })
            }
        };
        Ok(Some(vec![action]))
    }

    /// A motion moves the cursor, or completes the pending operator.
    fn motion(&self, mode: Mode, motion: Motion) -> Result<Option<Vec<Action>>, crate::Error> {
        match (self.operator, mode) {
            (Some((operator, _)), Mode::Insert(track)) => {
                Ok(Some(vec![Action::Edit(EditAction::Operate {
                    track,
                    operator,
                    motion,
                })]))
            }
            (Some(_), Mode::Normal) => Err(self.invalid(mode)),
            (None, _) => Ok(Some(vec![Action::Edit(EditAction::Motion(motion))])),
        }
    }
}

/// How a key shows in messages: `w`, `^w`, or `<BS>`.
fn key_name(key: Key) -> String {
    match key.code {
        KeyCode::Char(char) if key.modifiers.control => format!("^{char}"),
        KeyCode::Char(' ') => "<Space>".to_string(),
        KeyCode::Char(char) => char.to_string(),
        KeyCode::Backspace if key.modifiers.shift => "<S-BS>".to_string(),
        KeyCode::Backspace => "<BS>".to_string(),
        KeyCode::Delete => "<Del>".to_string(),
        KeyCode::Esc => "<Esc>".to_string(),
        KeyCode::Left => "<Left>".to_string(),
        KeyCode::Right => "<Right>".to_string(),
        KeyCode::Up => "<Up>".to_string(),
        KeyCode::Down => "<Down>".to_string(),
        code => format!("<{code}>"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn key(name: &str) -> Key {
        let (modifiers, rest) = match name.strip_prefix('^') {
            Some(rest) if !rest.is_empty() => (KeyModifiers::CONTROL, rest),
            _ => (KeyModifiers::NONE, name),
        };
        let code = match rest {
            "<Space>" => KeyCode::Char(' '),
            "<BS>" => KeyCode::Backspace,
            "<S-BS>" => return Key::new(KeyCode::Backspace, KeyModifiers::SHIFT),
            "<Del>" => KeyCode::Delete,
            "<Esc>" => KeyCode::Esc,
            "<Left>" => KeyCode::Left,
            rest => KeyCode::Char(rest.chars().next().unwrap()),
        };
        Key::new(code, modifiers)
    }

    /// Types the keys, separated by spaces, and returns the last key's result.
    fn type_keys(keys: &str, mode: Mode) -> Result<Vec<Action>, String> {
        let mut pending = PendingKeys::default();
        let mut result = Ok(Vec::new());
        for name in keys.split(' ') {
            result = pending
                .push(key(name), mode)
                .map_err(|error| error.to_string());
        }
        result
    }

    fn columns(direction: Direction, count: u64) -> Action {
        Action::Edit(EditAction::Motion(Motion::Columns { direction, count }))
    }

    fn word(motion: WordMotion, big: bool, count: usize) -> Motion {
        Motion::Word { motion, big, count }
    }

    fn invalid(mode: &str, typed: &str) -> Result<Vec<Action>, String> {
        Err(format!("Invalid {mode} mode input: {typed}"))
    }

    #[rstest]
    #[case("g", Ok(vec![]))]
    #[case("g g", Ok(vec![Scroll::Top.into()]))]
    #[case("g G", Ok(vec![Scroll::Bottom.into()]))]
    #[case("1", Ok(vec![]))]
    #[case("g 1", invalid("normal", "g1"))]
    #[case("w", Ok(vec![Action::Edit(EditAction::Motion(word(WordMotion::NextStart, false, 1)))]))]
    #[case("b", Ok(vec![Action::Edit(EditAction::Motion(word(WordMotion::PreviousStart, false, 1)))]))]
    #[case("e", Ok(vec![Action::Edit(EditAction::Motion(word(WordMotion::NextEnd, false, 1)))]))]
    #[case("h", Ok(vec![columns(Direction::Left, 1)]))]
    #[case("l", Ok(vec![columns(Direction::Right, 1)]))]
    #[case("j", Ok(vec![Scroll::Down(1).into()]))]
    #[case("k", Ok(vec![Scroll::Up(1).into()]))]
    #[case("z", Ok(vec![Action::from(Zoom::In(2))]))]
    #[case("o", Ok(vec![Action::from(Zoom::Out(2))]))]
    #[case("g e", Ok(vec![Action::Edit(EditAction::Motion(word(WordMotion::PreviousEnd, false, 1)))]))]
    #[case("g E", Ok(vec![Action::Edit(EditAction::Motion(word(WordMotion::PreviousEnd, true, 1)))]))]
    #[case("3 w", Ok(vec![Action::Edit(EditAction::Motion(word(WordMotion::NextStart, false, 3)))]))]
    #[case("5 l", Ok(vec![columns(Direction::Right, 5)]))]
    #[case("1 0 z", Ok(vec![Action::from(Zoom::In(20))]))]
    #[case("x", invalid("normal", "x"))]
    #[case("g x", invalid("normal", "gx"))]
    #[case("3 x", invalid("normal", "3x"))]
    #[case("3 g x", invalid("normal", "3gx"))]
    #[case("y", invalid("normal", "y"))]
    #[case("p", invalid("normal", "p"))]
    #[case("{", invalid("normal", "{"))]
    #[case("}", invalid("normal", "}"))]
    fn test_normal_mode(#[case] keys: &str, #[case] expected: Result<Vec<Action>, String>) {
        assert_eq!(type_keys(keys, Mode::Normal), expected);
    }
}
