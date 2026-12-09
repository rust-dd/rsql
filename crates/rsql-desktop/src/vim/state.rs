use super::motion::{Find, Motion, Reach};
use super::operator::{Applied, Operator};
use super::text::Text;
use super::{History, Host, Key, Mode, Outcome, Response, Selection};
use ropey::Rope;

/// Vim state for one editor. The editor owns the text and the selection.
pub struct Vim {
    pub(super) mode: Mode,
    pub(super) pending: Pending,
    pub(super) anchor: usize,
    pub(super) head: usize,
    /// The column vertical motions aim for; `usize::MAX` keeps to row ends after `$`.
    pub(super) column: Option<usize>,
    pub(super) last_find: Option<Find>,
    expected: Option<Selection>,
    /// After undo or redo, a selection the editor restores does not start Visual mode.
    collapse: bool,
}

#[derive(Default)]
pub(super) struct Pending {
    pub count: Option<usize>,
    /// The operator waiting for a motion, with the count typed before it.
    pub operator: Option<(Operator, Option<usize>)>,
    pub prefix: Option<Prefix>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.count.is_none() && self.operator.is_none() && self.prefix.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Prefix {
    G,
    Find { forward: bool, till: bool },
    Replace,
    Object { around: bool },
}

pub(super) enum MotionKey {
    Ready(Motion),
    Prefix(Prefix),
}

impl Default for Vim {
    fn default() -> Self {
        Self::new()
    }
}

impl Vim {
    pub fn new() -> Self {
        Self {
            mode: Mode::Normal,
            pending: Pending::default(),
            anchor: 0,
            head: 0,
            column: None,
            last_find: None,
            expected: None,
            collapse: false,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn key(
        &mut self,
        key: Key,
        text: &Rope,
        selection: &Selection,
        host: &mut dyn Host,
    ) -> Response {
        if self.expected.as_ref() != Some(selection) {
            self.adopt(Text(text), selection);
        }
        self.collapse = false;
        let response = match self.mode {
            Mode::Insert => self.insert_key(key, Text(text), selection),
            Mode::Normal => self.normal_key(key, text, selection, host),
            Mode::Visual | Mode::VisualLine => self.visual_key(key, text, host),
        };
        if let Response::Handled(outcome) = &response {
            if let Some(selection) = &outcome.selection {
                self.expected = Some(selection.clone());
            }
            self.collapse = outcome.history.is_some();
        }
        response
    }

    /// Adopts a selection changed outside Vim, such as by the mouse, and returns the
    /// selection the editor should show instead, if any.
    pub fn sync(&mut self, text: &Rope, selection: &Selection) -> Option<Selection> {
        if self.expected.as_ref() == Some(selection) {
            return None;
        }
        let t = Text(text);
        self.adopt(t, selection);
        self.collapse = false;
        let wanted = match self.mode {
            Mode::Insert => selection.clone(),
            Mode::Normal => Selection::caret(self.head),
            Mode::Visual | Mode::VisualLine => self.visual_selection(t),
        };
        self.expected = Some(wanted.clone());
        (wanted != *selection).then_some(wanted)
    }

    fn adopt(&mut self, t: Text, selection: &Selection) {
        self.pending = Pending::default();
        self.column = None;
        if self.mode == Mode::Insert {
            return;
        }
        let range = &selection.range;
        if range.is_empty() || self.collapse {
            self.mode = Mode::Normal;
            self.head = t.clamp(range.start);
            return;
        }
        let last = t.prev(range.end);
        (self.anchor, self.head) = if selection.reversed {
            (last, range.start)
        } else {
            (range.start, last)
        };
        if self.mode != Mode::VisualLine || self.visual_selection(t) != *selection {
            self.mode = Mode::Visual;
        }
    }

    fn insert_key(&mut self, key: Key, t: Text, selection: &Selection) -> Response {
        if !matches!(key, Key::Escape | Key::Ctrl('[')) {
            return Response::Pass;
        }
        let head = selection.head();
        let caret = if head > t.row_start(t.row(head)) {
            t.prev(head)
        } else {
            head
        };
        self.enter_normal(t.clamp(caret))
    }

    pub(super) fn enter_normal(&mut self, caret: usize) -> Response {
        self.mode = Mode::Normal;
        self.pending = Pending::default();
        self.column = None;
        self.head = caret;
        Self::select(Selection::caret(caret))
    }

    pub(super) fn select(selection: Selection) -> Response {
        Response::Handled(Outcome {
            selection: Some(selection),
            ..Outcome::default()
        })
    }

    pub(super) fn wait() -> Response {
        Response::Handled(Outcome::default())
    }

    pub(super) fn cancel(&mut self) -> Response {
        self.pending = Pending::default();
        Self::wait()
    }

    pub(super) fn escape(&mut self) -> Response {
        if self.pending.is_empty() {
            Response::Pass
        } else {
            self.cancel()
        }
    }

    pub(super) fn history(&mut self, history: History) -> Response {
        self.pending = Pending::default();
        Response::Handled(Outcome {
            history: Some(history),
            ..Outcome::default()
        })
    }

    pub(super) fn visual_selection(&self, t: Text) -> Selection {
        let (start, end) = (self.anchor.min(self.head), self.anchor.max(self.head));
        let range = if self.mode == Mode::VisualLine {
            t.row_span(t.row(start), t.row(end))
        } else {
            start..t.next(end)
        };
        Selection {
            range,
            reversed: self.head < self.anchor,
        }
    }

    /// Accumulates a count digit; a leading `0` is the motion to the row start instead.
    pub(super) fn count_digit(&mut self, key: Key) -> bool {
        let Key::Char(c @ '0'..='9') = key else {
            return false;
        };
        if c == '0' && self.pending.count.is_none() {
            return false;
        }
        let digit = c as usize - '0' as usize;
        let count = self.pending.count.unwrap_or(0) * 10 + digit;
        self.pending.count = Some(count.min(99_999));
        true
    }

    /// The count for the command, multiplying a count typed before an operator.
    pub(super) fn take_count(&mut self) -> Option<usize> {
        let typed = self.pending.count.take();
        let before = self.pending.operator.and_then(|(_, count)| count);
        match (before, typed) {
            (None, None) => None,
            (before, typed) => Some(before.unwrap_or(1) * typed.unwrap_or(1)),
        }
    }

    pub(super) fn motion_key(&self, key: Key) -> Option<MotionKey> {
        let motion = match key {
            Key::Char('h') | Key::Left => Motion::Left,
            Key::Backspace => Motion::CharBack,
            Key::Char('l') | Key::Right => Motion::Right,
            Key::Char(' ') => Motion::CharForward,
            Key::Char('j') | Key::Down => Motion::Down,
            Key::Char('k') | Key::Up => Motion::Up,
            Key::Char('0') | Key::Home => Motion::LineStart,
            Key::Char('^') => Motion::FirstNonBlank,
            Key::Char('$') | Key::End => Motion::LineEnd,
            Key::Char('+') | Key::Enter => Motion::NextLine,
            Key::Char('-') => Motion::PreviousLine,
            Key::Char('w') => Motion::WordStart { big: false },
            Key::Char('W') => Motion::WordStart { big: true },
            Key::Char('e') => Motion::WordEnd { big: false },
            Key::Char('E') => Motion::WordEnd { big: true },
            Key::Char('b') => Motion::PreviousWordStart { big: false },
            Key::Char('B') => Motion::PreviousWordStart { big: true },
            Key::Char('G') => Motion::LastLine,
            Key::Char('%') => Motion::Bracket,
            Key::Char('}') => Motion::ParagraphForward,
            Key::Char('{') => Motion::ParagraphBack,
            Key::Ctrl('d') => Motion::HalfPageDown,
            Key::Ctrl('u') => Motion::HalfPageUp,
            Key::Char(';') => Motion::Find(self.last_find?, true),
            Key::Char(',') => {
                let find = self.last_find?;
                Motion::Find(
                    Find {
                        forward: !find.forward,
                        ..find
                    },
                    true,
                )
            }
            Key::Char('g') => return Some(MotionKey::Prefix(Prefix::G)),
            Key::Char(c @ ('f' | 'F' | 't' | 'T')) => {
                return Some(MotionKey::Prefix(Prefix::Find {
                    forward: c.is_lowercase(),
                    till: c.eq_ignore_ascii_case(&'t'),
                }));
            }
            _ => return None,
        };
        Some(MotionKey::Ready(motion))
    }

    pub(super) fn prefixed_motion(&mut self, prefix: Prefix, key: Key) -> Option<Motion> {
        match (prefix, key) {
            (Prefix::G, Key::Char('g')) => Some(Motion::FirstLine),
            (Prefix::G, Key::Char('e')) => Some(Motion::PreviousWordEnd { big: false }),
            (Prefix::G, Key::Char('E')) => Some(Motion::PreviousWordEnd { big: true }),
            (Prefix::Find { forward, till }, Key::Char(target)) => {
                let find = Find {
                    forward,
                    till,
                    target,
                };
                self.last_find = Some(find);
                Some(Motion::Find(find, false))
            }
            _ => None,
        }
    }

    /// Moves `from` by `motion`, tracking the column vertical motions keep.
    pub(super) fn travel(
        &mut self,
        motion: Motion,
        t: Text,
        from: usize,
        count: Option<usize>,
        host: &dyn Host,
    ) -> Option<usize> {
        let column = self.column.unwrap_or_else(|| t.column(from));
        let reach = Reach {
            count,
            column,
            page_rows: host.page_rows(),
            operator: false,
        };
        let target = motion.apply(t, from, &reach)?;
        self.column = if motion.is_vertical() {
            Some(column)
        } else if motion == Motion::LineEnd {
            Some(usize::MAX)
        } else {
            None
        };
        Some(t.clamp(target.offset))
    }

    pub(super) fn finish(&mut self, applied: Applied, host: &mut dyn Host) -> Response {
        if let Some(register) = applied.register {
            host.write_register(register);
        }
        self.mode = applied.mode;
        self.pending = Pending::default();
        self.column = None;
        self.head = applied.caret;
        Response::Handled(Outcome {
            edit: applied.edit,
            selection: Some(Selection::caret(applied.caret)),
            history: None,
        })
    }
}
