use super::text::{Text, edited};
use super::{Mode, Register};
use ropey::Rope;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operator {
    Delete,
    Change,
    Yank,
}

impl Operator {
    pub fn from_key(c: char) -> Option<Self> {
        match c {
            'd' => Some(Self::Delete),
            'c' => Some(Self::Change),
            'y' => Some(Self::Yank),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Region {
    Chars(Range<usize>),
    /// Whole rows `first..=last`.
    Rows(usize, usize),
}

pub(super) struct Applied {
    pub edit: Option<(Range<usize>, String)>,
    pub caret: usize,
    pub mode: Mode,
    pub register: Option<Register>,
}

impl Applied {
    fn normal(edit: (Range<usize>, String), after: &Rope, caret: usize) -> Self {
        Self {
            edit: Some(edit),
            caret: Text(after).clamp(caret),
            mode: Mode::Normal,
            register: None,
        }
    }
}

pub(super) fn operate(rope: &Rope, operator: Operator, region: Region, caret: usize) -> Applied {
    let t = Text(rope);
    match region {
        Region::Chars(range) => {
            let register = Some(Register {
                text: t.slice(range.clone()),
                linewise: false,
            });
            let (edit, caret, mode) = match operator {
                Operator::Yank => (None, t.clamp(range.start), Mode::Normal),
                Operator::Delete => {
                    let after = edited(rope, &range, "");
                    let caret = Text(&after).clamp(range.start);
                    (Some((range, String::new())), caret, Mode::Normal)
                }
                Operator::Change => (
                    Some((range.clone(), String::new())),
                    range.start,
                    Mode::Insert,
                ),
            };
            Applied {
                edit,
                caret,
                mode,
                register,
            }
        }
        Region::Rows(first, last) => {
            let last = last.min(t.last_row());
            let mut span = t.row_span(first, last);
            let mut text = t.slice(span.clone());
            if !text.ends_with('\n') {
                text.push('\n');
            }
            let register = Some(Register {
                text,
                linewise: true,
            });
            match operator {
                Operator::Yank => {
                    let row = t.row(caret);
                    let caret = if first < row {
                        t.at_column(first, t.column(caret))
                    } else {
                        caret
                    };
                    Applied {
                        edit: None,
                        caret,
                        mode: Mode::Normal,
                        register,
                    }
                }
                Operator::Delete => {
                    // The last row has no line break after it, so the one before it goes instead.
                    if last == t.last_row() && first > 0 {
                        span.start -= 1;
                    }
                    let after = edited(rope, &span, "");
                    let at = Text(&after);
                    let caret = at.first_non_blank(first.min(at.last_row()));
                    Applied {
                        edit: Some((span, String::new())),
                        caret,
                        mode: Mode::Normal,
                        register,
                    }
                }
                Operator::Change => {
                    let range = t.indent_end(first)..t.row_end(last);
                    Applied {
                        edit: Some((range.clone(), String::new())),
                        caret: range.start,
                        mode: Mode::Insert,
                        register,
                    }
                }
            }
        }
    }
}

pub(super) fn paste(
    rope: &Rope,
    caret: usize,
    register: &Register,
    before: bool,
    count: usize,
) -> Applied {
    let t = Text(rope);
    let body = register.text.repeat(count.max(1));
    if register.linewise {
        let body = if body.ends_with('\n') {
            body
        } else {
            body + "\n"
        };
        let row = t.row(caret);
        let (at, insert, target) = if before {
            (t.row_start(row), body, row)
        } else if row < t.last_row() {
            (t.row_start(row + 1), body, row + 1)
        } else {
            (t.len(), format!("\n{}", &body[..body.len() - 1]), row + 1)
        };
        let after = edited(rope, &(at..at), &insert);
        let caret = Text(&after).first_non_blank(target);
        return Applied::normal((at..at, insert), &after, caret);
    }
    let at = if before || t.char_at(caret).is_none_or(|c| c == '\n') {
        caret
    } else {
        t.next(caret)
    };
    let after = edited(rope, &(at..at), &body);
    let caret = if body.contains('\n') {
        at
    } else {
        Text(&after).prev(at + body.len())
    };
    Applied::normal((at..at, body), &after, caret)
}

/// Replaces a Visual selection with `register`, returning what it replaced.
pub(super) fn paste_over(rope: &Rope, region: Region, register: &Register) -> (Applied, Register) {
    let t = Text(rope);
    match region {
        Region::Chars(range) => {
            let replaced = Register {
                text: t.slice(range.clone()),
                linewise: false,
            };
            let insert = if register.linewise {
                format!("\n{}", register.text)
            } else {
                register.text.clone()
            };
            let after = edited(rope, &range, &insert);
            let caret = if register.linewise {
                Text(&after).first_non_blank(t.row(range.start) + 1)
            } else {
                Text(&after).prev(range.start + insert.len())
            };
            (Applied::normal((range, insert), &after, caret), replaced)
        }
        Region::Rows(first, last) => {
            let span = t.row_span(first, last);
            let mut text = t.slice(span.clone());
            let mut insert = register.text.clone();
            if !insert.ends_with('\n') {
                insert.push('\n');
            }
            if !text.ends_with('\n') {
                insert.pop();
                text.push('\n');
            }
            let after = edited(rope, &span, &insert);
            let caret = Text(&after).first_non_blank(first);
            let replaced = Register {
                text,
                linewise: true,
            };
            (Applied::normal((span, insert), &after, caret), replaced)
        }
    }
}

pub(super) fn join(rope: &Rope, first: usize, last: usize) -> Option<Applied> {
    let t = Text(rope);
    let last = last.min(t.last_row());
    if last <= first {
        return None;
    }
    let start = t.row_end(first);
    let mut tail = t.slice(t.row_start(first)..start).chars().last();
    let mut joined = String::new();
    let mut caret = start;
    for row in first + 1..=last {
        let content = t.slice(t.indent_end(row)..t.row_end(row));
        let space = !content.is_empty()
            && !content.starts_with(')')
            && tail.is_some_and(|c| !c.is_whitespace());
        caret = start + joined.len();
        if space {
            joined.push(' ');
        }
        joined.push_str(&content);
        tail = content.chars().last().or(tail);
    }
    let range = start..t.row_end(last);
    let after = edited(rope, &range, &joined);
    Some(Applied::normal((range, joined), &after, caret))
}

/// Rewrites each character of `range` except line breaks.
pub(super) fn rewrite(
    rope: &Rope,
    range: Range<usize>,
    f: impl Fn(char) -> String,
) -> (Range<usize>, String) {
    let text = Text(rope).slice(range.clone());
    let rewritten = text
        .chars()
        .map(|c| if c == '\n' { c.to_string() } else { f(c) })
        .collect::<String>();
    (range, rewritten)
}

pub(super) fn toggle_case(c: char) -> String {
    if c.is_lowercase() {
        c.to_uppercase().collect()
    } else {
        c.to_lowercase().collect()
    }
}
