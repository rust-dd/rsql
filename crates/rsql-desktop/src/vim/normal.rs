use super::motion::{Kind, Motion, Reach, Target, current_word_end, word_end};
use super::object::object;
use super::operator::{self, Applied, Operator, Region};
use super::state::{MotionKey, Prefix, Vim};
use super::text::{Text, edited};
use super::{History, Host, Key, Mode, Outcome, Response, Selection};
use ropey::Rope;

impl Vim {
    pub(super) fn normal_key(
        &mut self,
        key: Key,
        rope: &Rope,
        selection: &Selection,
        host: &mut dyn Host,
    ) -> Response {
        let t = Text(rope);
        let caret = t.clamp(selection.head());
        if let Some(prefix) = self.pending.prefix.take() {
            return self.normal_prefix(prefix, key, rope, caret, host);
        }
        if self.count_digit(key) {
            return Self::wait();
        }
        if matches!(key, Key::Escape | Key::Ctrl('[')) {
            return self.escape();
        }
        if let Some((operator, _)) = self.pending.operator {
            return self.operator_key(operator, key, rope, caret, host);
        }
        match self.motion_key(key) {
            Some(MotionKey::Ready(motion)) => return self.move_caret(motion, t, caret, host),
            Some(MotionKey::Prefix(prefix)) => {
                self.pending.prefix = Some(prefix);
                return Self::wait();
            }
            None => {}
        }
        self.normal_command(key, rope, caret, host)
    }

    fn move_caret(&mut self, motion: Motion, t: Text, caret: usize, host: &dyn Host) -> Response {
        let count = self.take_count();
        self.pending = Default::default();
        match self.travel(motion, t, caret, count, host) {
            Some(caret) => {
                self.head = caret;
                Self::select(Selection::caret(caret))
            }
            None => Self::wait(),
        }
    }

    fn normal_prefix(
        &mut self,
        prefix: Prefix,
        key: Key,
        rope: &Rope,
        caret: usize,
        host: &mut dyn Host,
    ) -> Response {
        let t = Text(rope);
        match (prefix, key) {
            (Prefix::Replace, Key::Char(c)) => self.replace_chars(rope, caret, c),
            (Prefix::Object { around }, Key::Char(target)) => {
                let Some((operator, _)) = self.pending.operator else {
                    return self.cancel();
                };
                let Some((range, rows)) = object(t, caret, target, around) else {
                    return self.cancel();
                };
                let region = if rows {
                    Region::Rows(t.row(range.start), t.row(range.end - 1))
                } else {
                    Region::Chars(range)
                };
                self.operate(operator, region, rope, caret, host)
            }
            _ => match self.prefixed_motion(prefix, key) {
                Some(motion) => match self.pending.operator {
                    Some((operator, _)) => self.operate_motion(operator, motion, rope, caret, host),
                    None => self.move_caret(motion, t, caret, host),
                },
                None => self.cancel(),
            },
        }
    }

    fn operator_key(
        &mut self,
        operator: Operator,
        key: Key,
        rope: &Rope,
        caret: usize,
        host: &mut dyn Host,
    ) -> Response {
        let t = Text(rope);
        if let Key::Char(c) = key {
            if Operator::from_key(c) == Some(operator) {
                let rows = self.take_count().unwrap_or(1);
                let row = t.row(caret);
                return self.operate(
                    operator,
                    Region::Rows(row, row + rows - 1),
                    rope,
                    caret,
                    host,
                );
            }
            if c == 'i' || c == 'a' {
                self.pending.prefix = Some(Prefix::Object { around: c == 'a' });
                return Self::wait();
            }
        }
        match self.motion_key(key) {
            Some(MotionKey::Ready(motion)) => {
                self.operate_motion(operator, motion, rope, caret, host)
            }
            Some(MotionKey::Prefix(prefix)) => {
                self.pending.prefix = Some(prefix);
                Self::wait()
            }
            None => self.cancel(),
        }
    }

    fn operate_motion(
        &mut self,
        operator: Operator,
        motion: Motion,
        rope: &Rope,
        caret: usize,
        host: &mut dyn Host,
    ) -> Response {
        let t = Text(rope);
        let count = self.take_count();
        let target = match motion {
            // `cw` on a word changes to its end and keeps the blanks after it.
            Motion::WordStart { big }
                if operator == Operator::Change
                    && t.char_at(caret).is_some_and(|c| !c.is_whitespace()) =>
            {
                let end = (1..count.unwrap_or(1)).fold(current_word_end(t, caret, big), |at, _| {
                    word_end(t, at, big)
                });
                Some(Target {
                    offset: end,
                    kind: Kind::Inclusive,
                })
            }
            _ => {
                let reach = Reach {
                    count,
                    column: self.column.unwrap_or_else(|| t.column(caret)),
                    page_rows: host.page_rows(),
                    operator: true,
                };
                motion.apply(t, caret, &reach)
            }
        };
        let Some(target) = target else {
            return self.cancel();
        };
        let region = region(t, caret, target);
        self.operate(operator, region, rope, caret, host)
    }

    pub(super) fn operate(
        &mut self,
        operator: Operator,
        region: Region,
        rope: &Rope,
        caret: usize,
        host: &mut dyn Host,
    ) -> Response {
        if matches!(&region, Region::Chars(range) if range.is_empty()) {
            return self.cancel();
        }
        let applied = operator::operate(rope, operator, region, caret);
        self.finish(applied, host)
    }

    fn normal_command(
        &mut self,
        key: Key,
        rope: &Rope,
        caret: usize,
        host: &mut dyn Host,
    ) -> Response {
        let t = Text(rope);
        let row = t.row(caret);
        let Key::Char(c) = key else {
            return match key {
                Key::Delete => self.normal_command(Key::Char('x'), rope, caret, host),
                Key::Ctrl('r') => {
                    let count = self.take_count().unwrap_or(1);
                    self.history(History::Redo(count))
                }
                Key::Ctrl(_) => {
                    self.pending = Default::default();
                    Response::Pass
                }
                _ => self.cancel(),
            };
        };
        if let Some(operator) = Operator::from_key(c) {
            self.pending.operator = Some((operator, self.pending.count.take()));
            return Self::wait();
        }
        let count = self.take_count().unwrap_or(1);
        let last_row = (row + count - 1).min(t.last_row());
        let chars_right = || caret..t.forward_in_row(caret, count, t.row_end(row));
        match c {
            'x' => self.operate(
                Operator::Delete,
                Region::Chars(chars_right()),
                rope,
                caret,
                host,
            ),
            'X' => {
                let range = t.back_in_row(caret, count)..caret;
                self.operate(Operator::Delete, Region::Chars(range), rope, caret, host)
            }
            'D' | 'C' => {
                let operator = if c == 'D' {
                    Operator::Delete
                } else {
                    Operator::Change
                };
                let range = caret..t.row_end(last_row);
                if range.is_empty() && operator == Operator::Change {
                    return self.insert_at(caret);
                }
                self.operate(operator, Region::Chars(range), rope, caret, host)
            }
            's' => match chars_right() {
                range if range.is_empty() => self.insert_at(caret),
                range => self.operate(Operator::Change, Region::Chars(range), rope, caret, host),
            },
            'S' => self.operate(
                Operator::Change,
                Region::Rows(row, last_row),
                rope,
                caret,
                host,
            ),
            'Y' => self.operate(
                Operator::Yank,
                Region::Rows(row, last_row),
                rope,
                caret,
                host,
            ),
            'p' | 'P' => match host.read_register() {
                Some(register) => {
                    let applied = operator::paste(rope, caret, &register, c == 'P', count);
                    self.finish(applied, host)
                }
                None => self.cancel(),
            },
            'J' => match operator::join(rope, row, row + count.max(2) - 1) {
                Some(applied) => self.finish(applied, host),
                None => self.cancel(),
            },
            '~' => {
                let (range, text) = operator::rewrite(rope, chars_right(), operator::toggle_case);
                let after = edited(rope, &range, &text);
                let caret = range.start + text.len();
                self.finish(edit_applied(range, text, Text(&after).clamp(caret)), host)
            }
            'r' => {
                self.pending.count = Some(count);
                self.pending.prefix = Some(Prefix::Replace);
                Self::wait()
            }
            'i' => self.insert_at(caret),
            'a' => match t.char_at(caret) {
                Some(c) if c != '\n' => self.insert_at(t.next(caret)),
                _ => self.insert_at(caret),
            },
            'I' => self.insert_at(t.indent_end(row)),
            'A' => self.insert_at(t.row_end(row)),
            'o' | 'O' => {
                let indent = t.slice(t.row_start(row)..t.indent_end(row));
                let (at, text, caret) = if c == 'o' {
                    let at = t.row_end(row);
                    (at, format!("\n{indent}"), at + 1 + indent.len())
                } else {
                    let at = t.row_start(row);
                    (at, format!("{indent}\n"), at + indent.len())
                };
                let mut applied = edit_applied(at..at, text, caret);
                applied.mode = Mode::Insert;
                self.finish(applied, host)
            }
            'v' | 'V' => {
                self.mode = if c == 'v' {
                    Mode::Visual
                } else {
                    Mode::VisualLine
                };
                self.pending = Default::default();
                (self.anchor, self.head) = (caret, caret);
                Self::select(self.visual_selection(t))
            }
            'u' => self.history(History::Undo(count)),
            _ => self.cancel(),
        }
    }

    fn replace_chars(&mut self, rope: &Rope, caret: usize, c: char) -> Response {
        let t = Text(rope);
        let count = self.pending.count.take().unwrap_or(1);
        let end = t.forward_in_row(caret, count, t.row_end(t.row(caret)));
        if t.slice(caret..end).chars().count() < count {
            return self.cancel();
        }
        let (range, text) = operator::rewrite(rope, caret..end, |_| c.to_string());
        let after = edited(rope, &range, &text);
        let caret = Text(&after).prev(range.start + text.len());
        self.pending = Default::default();
        let response = Response::Handled(Outcome {
            edit: Some((range, text)),
            selection: Some(Selection::caret(caret)),
            history: None,
        });
        self.head = caret;
        response
    }

    pub(super) fn insert_at(&mut self, offset: usize) -> Response {
        self.mode = Mode::Insert;
        self.pending = Default::default();
        self.column = None;
        Self::select(Selection::caret(offset))
    }
}

pub(super) fn edit_applied(range: std::ops::Range<usize>, text: String, caret: usize) -> Applied {
    Applied {
        edit: Some((range, text)),
        caret,
        mode: Mode::Normal,
        register: None,
    }
}

/// The text between the caret and a motion's target, following `:h exclusive`.
fn region(t: Text, from: usize, target: Target) -> Region {
    let (start, end) = (from.min(target.offset), from.max(target.offset));
    let (first, last) = (t.row(start), t.row(end));
    match target.kind {
        Kind::Linewise => Region::Rows(first, last),
        Kind::Inclusive => Region::Chars(start..t.inclusive_end(end)),
        Kind::Exclusive if end > start && last > first && end == t.row_start(last) => {
            if start <= t.indent_end(first) {
                Region::Rows(first, last - 1)
            } else {
                Region::Chars(start..t.row_end(last - 1))
            }
        }
        Kind::Exclusive => Region::Chars(start..end),
    }
}
