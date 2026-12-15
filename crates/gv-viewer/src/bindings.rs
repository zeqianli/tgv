use crate::input_macros::bindings;
use crate::keys::{
    Key,
    KeyCode::{self, *},
    KeyModifiers,
};

bindings! {
    NormalAndInsert {
        Left [ch('h')] [plain(Left)] => "Move left by 1 units.",
        FarLeft(columns: u64 = 30) [ch('H')] => format!("Move left by {columns} units."),
        Right [ch('l')] [plain(Right)] => "Move right by 1 columns.",
        FarRight(columns: u64 = 30) [ch('L')] => format!("Move right by {columns} columns."),
        ZoomIn(factor: u64 = 2) [ch('z')] => format!("Zoom in by {factor}X."),
        ZoomOut(factor: u64 = 2) [ch('o')] => format!("Zoom out by {factor}X."),
        Cancel [plain(Esc)] => "Cancel pending input. In insert mode, return to normal mode if nothing is pending.",
        Command [ch(':')] => "Enter command mode.",
        Search [ch('/')] => "Enter search mode.",
        NextStart [ch('w')] => "Move to the start of the next feature.",
        PreviousStart [ch('b')] => "Move to the start of the previous feature.",
        NextEnd [ch('e')] => "Move to the end of the next feature.",
        PreviousEnd [ch('g'), ch('e')] => "Move to the end of the previous feature.",
        BigNextStart [ch('W')] => "Move to the start of the next FEATURE.",
        BigPreviousStart [ch('B')] => "Move to the start of the previous FEATURE.",
        BigNextEnd [ch('E')] => "Move to the end of the next FEATURE.",
        BigPreviousEnd [ch('g'), ch('E')] => "Move to the end of the previous FEATURE.",
        Sidebar [ch('s')] => "Toggle the sidebar.",
        NextTrack [ctrl(Char('j'))] [ctrl(Down)] [WINDOW, ch('j')] [WINDOW, plain(Down)] => "Focus the next track, stopping at the last track.",
        PreviousTrack [ctrl(Char('k'))] [ctrl(Up)] [WINDOW, ch('k')] [WINDOW, plain(Up)] => "Focus the previous track, stopping at the first track.",
        NextWrap [WINDOW, ch('w')] => "Focus the next track, wrapping to the first.",
        PreviousWrap [WINDOW, ch('W')] => "Focus the previous track, wrapping to the last.",
        First [WINDOW, ch('t')] => "Focus the first track.",
        Last [WINDOW, ch('b')] => "Focus the last track.",
    }
}

bindings! {
    Normal {
        Down [ch('j')] [plain(Down)] => "Scroll down one row.",
        PageDown(rows: usize = 30) [ch('J')] => format!("Scroll down {rows} rows."),
        Up [ch('k')] [plain(Up)] => "Scroll up one row.",
        PageUp(rows: usize = 30) [ch('K')] => format!("Scroll up {rows} rows."),
        Top [ch('g'), ch('g')] => "Scroll to the first row.",
        Bottom [ch('g'), ch('G')] => "Scroll to the last row.",
        Insert [ch('i')] => "Enter insert mode to edit the focused BED track.",
        Append [ch('a')] => "Enter insert mode and move right one column to edit the focused BED track. ",
        Back [ch('u')] => "Undo the last navigation.",
        Forward [ctrl(Char('r'))] => "Redo the last navigation.",
    }
}

bindings! {
    Insert {
        Paint [ch(' ')] => "Add the bases under the cursor and move right one column.",
        RemoveLeft [plain(Backspace)] => "Move left one column and remove the bases there.",
        PaintLeft [Key::new(Backspace, KeyModifiers::SHIFT)] => "Move left one column and add the bases there.",
        Remove [ch('x')] [plain(Delete)] => "Remove the bases under the cursor.",
        EraseLeft [ch('X')] => "Remove the bases to the left and move onto them.",
        Erase [ch('d')] => "Follow with a motion to remove the bases it covers.",
        Undo [ch('u')] => "Undo the last edit.",
        Redo [ctrl(Char('r'))] => "Redo the last undone edit.",
    }
}

bindings! {
    Contig {
        Next [ch('j')] [plain(Down)] => "Move down by 1 contig.",
        Previous [ch('k')] [plain(Up)] => "Move up by 1 contig.",
        PageDown(n: usize = 30) [ch('}')] => format!("Move down by {n} contigs."),
        PageUp(n: usize = 30) [ch('{')] => format!("Move up by {n} contigs."),
        Jump [plain(Enter)] => "Switch to the selected contig and enter normal mode",
        Cancel [plain(Esc)] => "Return to normal mode without switching contig.",
    }
}

bindings! {
    Command {
        Submit [plain(Enter)] => "Execute the command.",
        Cancel [plain(Esc)] => "Cancel and return to the previous mode.",
        Backspace [plain(Backspace)] => "Delete the character before the cursor.",
        Left [plain(Left)] => "Move the cursor left.",
        Right [plain(Right)] => "Move the cursor right.",
    }
}

bindings! {
    Search {
        Submit [plain(Enter)] => "Execute the search.",
        Cancel [plain(Esc)] => "Cancel and return to the previous mode.",
        Backspace [plain(Backspace)] => "Delete the character before the cursor.",
        Left [plain(Left)] => "Move the cursor left.",
        Right [plain(Right)] => "Move the cursor right.",
    }
}

pub trait BindingAction: Copy {
    fn description(self) -> String;
}

pub struct Binding<T> {
    pub keys: &'static [&'static [Key]],
    pub action: T,
}

pub(crate) fn starts_sequence<T>(bindings: &[Binding<T>], key: Key) -> bool {
    bindings
        .iter()
        .flat_map(|binding| binding.keys)
        .any(|sequence| matches!(sequence, [first, _] if *first == key))
}

const fn plain(code: KeyCode) -> Key {
    Key::new(code, KeyModifiers::NONE)
}

const fn ch(c: char) -> Key {
    plain(Char(c))
}

const fn ctrl(code: KeyCode) -> Key {
    Key::new(code, KeyModifiers::CONTROL)
}

const WINDOW: Key = ctrl(Char('w'));

#[cfg(test)]
mod documented_input {
    use super::*;
    use crate::{
        keyboard::{
            InputMode,
            test_support::{keyboard, press, state, type_text},
        },
        keys::Mode,
        message::{Action, Direction, EditAction, Motion, Operator},
    };
    use gv_core::prelude::State;
    use rstest::rstest;
    use std::{collections::HashSet, fmt::Debug};

    fn check_bindings<T: Debug>(
        state: &State,
        mode: InputMode,
        bindings: &[Binding<T>],
        seen: &mut HashSet<&'static [Key]>,
    ) {
        for binding in bindings {
            let mut first = None;
            for &keys in binding.keys {
                let context = format!("{mode:?} {:?} {keys:?}", binding.action);
                assert!(seen.insert(keys), "{context}");
                let (text, cursor) = match mode {
                    InputMode::Command(_) => ("ls", 1),
                    InputMode::Search(_) => ("10", 1),
                    _ => ("", 0),
                };
                let mut input = keyboard(mode, text, cursor);
                input.contig_list_cursor = 40;
                let (last, prefix) = keys.split_last().expect(&context);
                for &key in prefix {
                    let actions = input.handle_key_event(key, state).expect(&context);
                    assert!(actions.is_empty() && !input.pending.is_empty(), "{context}");
                }
                let mut actions = input.handle_key_event(*last, state).expect(&context);
                if let InputMode::Editing(Mode::Insert(track)) = mode
                    && Insert::lookup(keys) == Some(Insert::Erase)
                {
                    assert!(actions.is_empty() && !input.pending.is_empty(), "{context}");
                    actions = press(&mut input, state, &type_text("3l"));
                    assert_eq!(
                        actions,
                        [Action::Edit(EditAction::Operate {
                            track,
                            operator: Operator::Erase,
                            motion: Motion::Columns {
                                direction: Direction::Right,
                                count: 3
                            },
                        })],
                        "{context}"
                    );
                }
                assert!(input.pending.is_empty(), "{context}");
                if mode == InputMode::Editing(Mode::Normal)
                    && NormalAndInsert::lookup(keys) == Some(NormalAndInsert::Cancel)
                {
                    assert!(actions.is_empty(), "{context}");
                } else {
                    assert!(!actions.is_empty(), "{context}");
                }
                assert!(
                    !actions.iter().any(|a| matches!(a, Action::Message(_))),
                    "{context}: {actions:?}"
                );
                let outcome = (actions, input.command, input.command_cursor);
                if let Some(expected) = &first {
                    assert_eq!(&outcome, expected, "{context}");
                } else {
                    first = Some(outcome);
                }
            }
        }
    }

    #[rstest]
    #[case::normal(InputMode::Editing(Mode::Normal))]
    #[case::insert(InputMode::Editing(Mode::Insert(1)))]
    #[case::command(InputMode::Command(Mode::Normal))]
    #[case::search(InputMode::Search(Mode::Normal))]
    #[case::contigs(InputMode::ContigList(Mode::Normal))]
    fn all_key_bindings(#[case] mode: InputMode) {
        let state = state(81);
        let mut seen = HashSet::new();
        if matches!(mode, InputMode::Editing(_)) {
            check_bindings(&state, mode, NormalAndInsert::ALL, &mut seen);
        }
        match mode {
            InputMode::Editing(Mode::Normal) => {
                check_bindings(&state, mode, Normal::ALL, &mut seen)
            }
            InputMode::Editing(Mode::Insert(_)) => {
                check_bindings(&state, mode, Insert::ALL, &mut seen)
            }
            InputMode::Command(_) => check_bindings(&state, mode, Command::ALL, &mut seen),
            InputMode::Search(_) => check_bindings(&state, mode, Search::ALL, &mut seen),
            InputMode::ContigList(_) => check_bindings(&state, mode, Contig::ALL, &mut seen),
        }
        assert!(!seen.is_empty());
    }
}
