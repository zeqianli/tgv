use crate::input_macros::bindings;
use crate::keys::{
    Key,
    KeyCode::{self, *},
    KeyModifiers,
};

bindings! {
    NormalAndInsert {
        @Left(columns: u64) {
            1 [ch('h')] [plain(Left)],
            30 [ch('H')],
        } =>   format!("Move left by {columns} units."),
        @Right(columns: u64) {
            1 [ch('l')] [plain(Right)],
            30 [ch('L')],
        } => format!("Move right by {columns} columns."),
        @ZoomIn(factor: u64) {
            2 [ch('z')],
        } => format!("Zoom in by {factor}X."),
        @ZoomOut(factor: u64) {
            2 [ch('o')],
        } => format!("Zoom out by {factor}X."),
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
        @Down(rows: usize) {
            1 [ch('j')] [plain(Down)],
            30 [ch('J')],
        } => match rows {
            1 => "Scroll down one row.".to_owned(),
            n => format!("Scroll down {n} rows."),
        },
        @Up(rows: usize) {
            1 [ch('k')] [plain(Up)],
            30 [ch('K')],
        } => match rows {
            1 => "Scroll up one row.".to_owned(),
            n => format!("Scroll up {n} rows."),
        },
        Top [ch('g'), ch('g')] => "Scroll to the first row.",
        Bottom [ch('g'), ch('G')] => "Scroll to the last row.",
        Insert [ch('i')] => "Edit the focused BED track at the cursor.",
        Append [ch('a')] => "Move right one column and enter insert mode.",
        Back [ch('u')] => "Go back in the jump history.",
        Forward [ctrl(Char('r'))] => "Go forward in the jump history.",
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
        @Move(delta: isize) {
            1 [ch('j')] [plain(Down)],
            -1 [ch('k')] [plain(Up)],
            30 [ch('}')],
            -30 [ch('{')],
        } => match delta {
            1 => "Select the next contig.".to_owned(),
            -1 => "Select the previous contig.".to_owned(),
            n if n > 0 => format!("Move down {n} contigs."),
            n => format!("Move up {} contigs.", n.unsigned_abs()),
        },
        Jump [plain(Enter)] => "Jump to the selected contig.",
        Cancel [plain(Esc)] => "Close the list without moving.",
    }
}

bindings! {
    Line {
        Submit [plain(Enter)] => "Run the command or search.",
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
