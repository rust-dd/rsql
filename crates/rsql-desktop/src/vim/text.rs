use ropey::{LineType, Rope};
use std::ops::Range;

/// Byte-offset navigation over editor rows, which end at `\n`.
#[derive(Clone, Copy)]
pub(super) struct Text<'a>(pub &'a Rope);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    Blank,
    Word,
    Punct,
}

pub(super) fn class(c: char, big: bool) -> Class {
    if c.is_whitespace() {
        Class::Blank
    } else if big || c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

pub(super) fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

impl<'a> Text<'a> {
    pub fn len(self) -> usize {
        self.0.len()
    }

    pub fn char_at(self, offset: usize) -> Option<char> {
        self.0.get_char(offset).ok()
    }

    pub fn next(self, offset: usize) -> usize {
        self.char_at(offset)
            .map_or(offset, |c| offset + c.len_utf8())
    }

    pub fn prev(self, offset: usize) -> usize {
        if offset == 0 {
            0
        } else {
            self.0.floor_char_boundary(offset.min(self.len()) - 1)
        }
    }

    pub fn rows(self) -> usize {
        self.0.len_lines(LineType::LF)
    }

    pub fn last_row(self) -> usize {
        self.rows() - 1
    }

    pub fn row(self, offset: usize) -> usize {
        self.0
            .byte_to_line_idx(offset.min(self.len()), LineType::LF)
    }

    pub fn row_start(self, row: usize) -> usize {
        if row >= self.rows() {
            self.len()
        } else {
            self.0.line_to_byte_idx(row, LineType::LF)
        }
    }

    /// Where the row's content ends: its line break, or the end of the text.
    pub fn row_end(self, row: usize) -> usize {
        if row + 1 >= self.rows() {
            return self.len();
        }
        let end = self.row_start(row + 1) - 1;
        if end > self.row_start(row) && self.char_at(end - 1) == Some('\r') {
            end - 1
        } else {
            end
        }
    }

    /// The whole rows `first..=last`, with the line break after `last` when there is one.
    pub fn row_span(self, first: usize, last: usize) -> Range<usize> {
        self.row_start(first)..self.row_start(last + 1)
    }

    pub fn is_empty_row(self, row: usize) -> bool {
        self.row_start(row) == self.row_end(row)
    }

    pub fn last_char(self, row: usize) -> usize {
        let (start, end) = (self.row_start(row), self.row_end(row));
        if end > start { self.prev(end) } else { start }
    }

    pub fn indent_end(self, row: usize) -> usize {
        let end = self.row_end(row);
        let mut offset = self.row_start(row);
        while offset < end && self.char_at(offset).is_some_and(is_blank) {
            offset = self.next(offset);
        }
        offset
    }

    pub fn first_non_blank(self, row: usize) -> usize {
        let offset = self.indent_end(row);
        if offset == self.row_end(row) {
            self.last_char(row)
        } else {
            offset
        }
    }

    pub fn column(self, offset: usize) -> usize {
        let start = self.row_start(self.row(offset));
        self.0.byte_to_char_idx(offset) - self.0.byte_to_char_idx(start)
    }

    /// The offset `column` chars into `row`, kept on the row's last char.
    pub fn at_column(self, row: usize, column: usize) -> usize {
        let first = self.0.byte_to_char_idx(self.row_start(row));
        let end = self.0.byte_to_char_idx(self.row_end(row));
        let last = if end > first { end - 1 } else { end };
        self.0
            .char_to_byte_idx(first.saturating_add(column).min(last))
    }

    /// Keeps a Normal mode caret on a character, never past the end of a non-empty row.
    pub fn clamp(self, offset: usize) -> usize {
        let offset = self.0.floor_char_boundary(offset.min(self.len()));
        let row = self.row(offset);
        let (start, end) = (self.row_start(row), self.row_end(row));
        if offset >= end && end > start {
            self.prev(end)
        } else {
            offset
        }
    }

    /// The end of a range that includes the character at `offset`, but not a line break.
    pub fn inclusive_end(self, offset: usize) -> usize {
        match self.char_at(offset) {
            Some('\n') | None => offset,
            Some(_) => self.next(offset),
        }
    }

    pub fn slice(self, range: Range<usize>) -> String {
        self.0.slice(range).to_string()
    }

    /// Advances `count` chars without leaving the row or passing `limit`.
    pub fn forward_in_row(self, offset: usize, count: usize, limit: usize) -> usize {
        let mut offset = offset;
        for _ in 0..count {
            if offset >= limit {
                break;
            }
            offset = self.next(offset);
        }
        offset.min(limit)
    }

    pub fn back_in_row(self, offset: usize, count: usize) -> usize {
        let start = self.row_start(self.row(offset));
        let mut offset = offset;
        for _ in 0..count {
            if offset <= start {
                break;
            }
            offset = self.prev(offset);
        }
        offset
    }
}

/// The text with `range` replaced, for computing where the caret lands afterwards.
pub(super) fn edited(rope: &Rope, range: &Range<usize>, insert: &str) -> Rope {
    let mut rope = rope.clone();
    rope.remove(range.clone());
    rope.insert(range.start, insert);
    rope
}
