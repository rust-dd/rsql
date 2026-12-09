//! Modal Vim editing over a rope, independent of the editor widget that hosts it.

mod bracket;
mod motion;
mod normal;
mod object;
mod operator;
mod state;
mod text;
mod visual;

use std::ops::Range;

pub use state::Vim;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual => "VISUAL",
            Self::VisualLine => "VISUAL LINE",
        }
    }

    pub fn is_visual(self) -> bool {
        matches!(self, Self::Visual | Self::VisualLine)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Escape,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Register {
    pub text: String,
    pub linewise: bool,
}

/// What Vim needs from the editor beyond the text and the selection.
pub trait Host {
    fn read_register(&mut self) -> Option<Register>;
    fn write_register(&mut self, register: Register);
    /// Rows the editor shows at once, for half-page scrolling.
    fn page_rows(&self) -> usize;
}

/// A byte range with the caret at its start when `reversed`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub range: Range<usize>,
    pub reversed: bool,
}

impl Selection {
    pub fn caret(offset: usize) -> Self {
        Self {
            range: offset..offset,
            reversed: false,
        }
    }

    pub fn head(&self) -> usize {
        if self.reversed {
            self.range.start
        } else {
            self.range.end
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    Undo(usize),
    Redo(usize),
}

/// Changes for the host to apply in order: the edit, then the selection, then history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub edit: Option<(Range<usize>, String)>,
    pub selection: Option<Selection>,
    pub history: Option<History>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    /// The key belongs to the editor, as typed text in Insert mode does.
    Pass,
    Handled(Outcome),
}
