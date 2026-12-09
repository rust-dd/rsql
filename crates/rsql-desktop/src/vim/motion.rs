use super::bracket::matching_bracket;
use super::text::{Class, Text, class};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Find {
    pub forward: bool,
    pub till: bool,
    pub target: char,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Motion {
    Left,
    Right,
    CharBack,
    CharForward,
    Up,
    Down,
    LineStart,
    FirstNonBlank,
    LineEnd,
    NextLine,
    PreviousLine,
    WordStart { big: bool },
    WordEnd { big: bool },
    PreviousWordStart { big: bool },
    PreviousWordEnd { big: bool },
    FirstLine,
    LastLine,
    Find(Find, bool),
    Bracket,
    ParagraphForward,
    ParagraphBack,
    HalfPageDown,
    HalfPageUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub offset: usize,
    pub kind: Kind,
}

pub(super) struct Reach {
    /// The count typed, if any; `G` and `gg` read it as a line number.
    pub count: Option<usize>,
    pub column: usize,
    pub page_rows: usize,
    /// Motions after an operator may end past the last character of a row.
    pub operator: bool,
}

impl Motion {
    pub fn is_vertical(self) -> bool {
        matches!(
            self,
            Self::Up | Self::Down | Self::HalfPageDown | Self::HalfPageUp
        )
    }

    pub fn apply(self, t: Text, from: usize, reach: &Reach) -> Option<Target> {
        let count = reach.count.unwrap_or(1).max(1);
        let row = t.row(from);
        match self {
            Self::Left => exclusive(t.back_in_row(from, count)),
            Self::Right => {
                let limit = if reach.operator {
                    t.row_end(row)
                } else {
                    t.last_char(row)
                };
                exclusive(t.forward_in_row(from, count, limit))
            }
            Self::CharBack => exclusive((0..count).fold(from, |at, _| char_back(t, at))),
            Self::CharForward => exclusive((0..count).fold(from, |at, _| char_forward(t, at))),
            Self::Up | Self::HalfPageUp => {
                let rows = if self == Self::Up {
                    count
                } else {
                    half_page(reach)
                };
                let target = row.checked_sub(rows).or((row > 0).then_some(0))?;
                linewise(t.at_column(target, reach.column))
            }
            Self::Down | Self::HalfPageDown => {
                let rows = if self == Self::Down {
                    count
                } else {
                    half_page(reach)
                };
                let target = (row + rows).min(t.last_row());
                (target != row).then(|| Target {
                    offset: t.at_column(target, reach.column),
                    kind: Kind::Linewise,
                })
            }
            Self::LineStart => exclusive(t.row_start(row)),
            Self::FirstNonBlank => exclusive(t.first_non_blank(row)),
            Self::LineEnd => {
                let row = (row + count - 1).min(t.last_row());
                inclusive(t.last_char(row))
            }
            Self::NextLine => {
                let target = (row + count).min(t.last_row());
                (target != row).then(|| Target {
                    offset: t.first_non_blank(target),
                    kind: Kind::Linewise,
                })
            }
            Self::PreviousLine => linewise(t.first_non_blank(row.checked_sub(count)?)),
            Self::WordStart { big } => {
                let mut at = from;
                for step in 0..count {
                    let stop_at_break = reach.operator && step + 1 == count;
                    at = next_word_start(t, at, big, stop_at_break);
                }
                exclusive(at)
            }
            Self::WordEnd { big } => inclusive((0..count).fold(from, |at, _| word_end(t, at, big))),
            Self::PreviousWordStart { big } => {
                exclusive((0..count).fold(from, |at, _| previous_word_start(t, at, big)))
            }
            Self::PreviousWordEnd { big } => {
                inclusive((0..count).fold(from, |at, _| previous_word_end(t, at, big)))
            }
            Self::FirstLine | Self::LastLine => {
                let default = if self == Self::FirstLine {
                    0
                } else {
                    t.last_row()
                };
                let row = reach
                    .count
                    .map_or(default, |n| n.saturating_sub(1))
                    .min(t.last_row());
                linewise(t.first_non_blank(row))
            }
            Self::Find(find, repeat) => find_in_row(t, from, find, count, repeat),
            Self::Bracket => inclusive(matching_bracket(t, from)?),
            Self::ParagraphForward => {
                let mut row = row;
                for _ in 0..count {
                    while row < t.last_row() && t.is_empty_row(row) {
                        row += 1;
                    }
                    while row < t.last_row() && !t.is_empty_row(row) {
                        row += 1;
                    }
                }
                if t.is_empty_row(row) {
                    exclusive(t.row_start(row))
                } else {
                    exclusive(t.len())
                }
            }
            Self::ParagraphBack => {
                let mut row = row;
                for _ in 0..count {
                    while row > 0 && t.is_empty_row(row) {
                        row -= 1;
                    }
                    while row > 0 && !t.is_empty_row(row) {
                        row -= 1;
                    }
                }
                exclusive(t.row_start(row))
            }
        }
    }
}

fn exclusive(offset: usize) -> Option<Target> {
    Some(Target {
        offset,
        kind: Kind::Exclusive,
    })
}

fn inclusive(offset: usize) -> Option<Target> {
    Some(Target {
        offset,
        kind: Kind::Inclusive,
    })
}

fn linewise(offset: usize) -> Option<Target> {
    Some(Target {
        offset,
        kind: Kind::Linewise,
    })
}

fn half_page(reach: &Reach) -> usize {
    (reach.page_rows / 2).max(1)
}

fn char_back(t: Text, at: usize) -> usize {
    let row = t.row(at);
    if at == t.row_start(row) && row > 0 {
        t.last_char(row - 1)
    } else {
        t.prev(at)
    }
}

fn char_forward(t: Text, at: usize) -> usize {
    let row = t.row(at);
    if at >= t.last_char(row) && row < t.last_row() {
        t.row_start(row + 1)
    } else {
        t.next(at).min(t.last_char(row))
    }
}

/// An empty row counts as a word, so word motions stop on it.
fn is_empty_row_at(t: Text, offset: usize) -> bool {
    t.char_at(offset) == Some('\n') && t.row_start(t.row(offset)) == offset
}

pub(super) fn next_word_start(t: Text, from: usize, big: bool, stop_at_break: bool) -> usize {
    let len = t.len();
    let mut at = from;
    if let Some(c) = t.char_at(at) {
        let start = class(c, big);
        if start != Class::Blank {
            while t
                .char_at(at)
                .is_some_and(|c| c != '\n' && class(c, big) == start)
            {
                at = t.next(at);
            }
        }
    }
    while let Some(c) = t.char_at(at) {
        if c == '\n' {
            if stop_at_break {
                return at;
            }
            at = t.next(at);
            if at >= len || is_empty_row_at(t, at) {
                return at;
            }
        } else if c.is_whitespace() {
            at = t.next(at);
        } else {
            break;
        }
    }
    at
}

pub(super) fn word_end(t: Text, from: usize, big: bool) -> usize {
    let mut at = t.next(from);
    while t.char_at(at).is_some_and(char::is_whitespace) {
        at = t.next(at);
    }
    let Some(c) = t.char_at(at) else {
        return from;
    };
    let word = class(c, big);
    loop {
        let next = t.next(at);
        match t.char_at(next) {
            Some(c) if !c.is_whitespace() && class(c, big) == word => at = next,
            _ => return at,
        }
    }
}

/// The end of the word under the caret, or of the next one when the caret is already on an end.
pub(super) fn current_word_end(t: Text, from: usize, big: bool) -> usize {
    let Some(c) = t.char_at(from) else {
        return from;
    };
    let word = class(c, big);
    let mut at = from;
    loop {
        let next = t.next(at);
        match t.char_at(next) {
            Some(c) if c != '\n' && class(c, big) == word => at = next,
            _ => return at,
        }
    }
}

pub(super) fn previous_word_start(t: Text, from: usize, big: bool) -> usize {
    if from == 0 {
        return 0;
    }
    let mut at = t.prev(from);
    loop {
        match t.char_at(at) {
            Some('\n') if is_empty_row_at(t, at) => return at,
            Some(c) if c.is_whitespace() && at > 0 => at = t.prev(at),
            _ => break,
        }
    }
    let Some(c) = t.char_at(at) else {
        return at;
    };
    let word = class(c, big);
    while at > 0 {
        let previous = t.prev(at);
        match t.char_at(previous) {
            Some(c) if !c.is_whitespace() && class(c, big) == word => at = previous,
            _ => break,
        }
    }
    at
}

fn previous_word_end(t: Text, from: usize, big: bool) -> usize {
    let mut at = from;
    if let Some(c) = t.char_at(at).filter(|c| !c.is_whitespace()) {
        let word = class(c, big);
        while at > 0 {
            let previous = t.prev(at);
            match t.char_at(previous) {
                Some(c) if !c.is_whitespace() && class(c, big) == word => at = previous,
                _ => break,
            }
        }
    }
    while at > 0 {
        at = t.prev(at);
        match t.char_at(at) {
            Some('\n') if is_empty_row_at(t, at) => return at,
            Some(c) if !c.is_whitespace() => return at,
            _ => {}
        }
    }
    0
}

fn find_in_row(t: Text, from: usize, find: Find, count: usize, repeat: bool) -> Option<Target> {
    let row = t.row(from);
    let (start, end) = (t.row_start(row), t.row_end(row));
    let mut at = from;
    // A repeated `t` would match the character right next to the caret again.
    if repeat && find.till {
        at = if find.forward {
            t.next(at)
        } else {
            t.prev(at).max(start)
        };
    }
    for _ in 0..count {
        loop {
            if find.forward {
                at = t.next(at);
                if at >= end {
                    return None;
                }
            } else {
                if at <= start {
                    return None;
                }
                at = t.prev(at);
            }
            if t.char_at(at) == Some(find.target) {
                break;
            }
        }
    }
    let (offset, kind) = match (find.forward, find.till) {
        (true, false) => (at, Kind::Inclusive),
        (true, true) => (t.prev(at), Kind::Inclusive),
        (false, false) => (at, Kind::Exclusive),
        (false, true) => (t.next(at), Kind::Exclusive),
    };
    Some(Target { offset, kind })
}
