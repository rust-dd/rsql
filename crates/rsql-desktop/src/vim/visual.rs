use super::normal::edit_applied;
use super::object::object;
use super::operator::{self, Operator, Region};
use super::state::{MotionKey, Prefix, Vim};
use super::text::{Text, edited};
use super::{Host, Key, Mode, Response};
use ropey::Rope;

impl Vim {
    pub(super) fn visual_key(&mut self, key: Key, rope: &Rope, host: &mut dyn Host) -> Response {
        let t = Text(rope);
        self.anchor = t.clamp(self.anchor);
        self.head = t.clamp(self.head);
        if let Some(prefix) = self.pending.prefix.take() {
            return self.visual_prefix(prefix, key, rope, host);
        }
        if self.count_digit(key) {
            return Self::wait();
        }
        match self.motion_key(key) {
            Some(MotionKey::Ready(motion)) => {
                let count = self.take_count();
                self.pending = Default::default();
                if let Some(head) = self.travel(motion, t, self.head, count, host) {
                    self.head = head;
                }
                return Self::select(self.visual_selection(t));
            }
            Some(MotionKey::Prefix(prefix)) => {
                self.pending.prefix = Some(prefix);
                return Self::wait();
            }
            None => {}
        }
        self.pending.count = None;
        let region = self.region(t);
        let rows = self.rows(t);
        let start = self.anchor.min(self.head);
        match key {
            Key::Escape | Key::Ctrl('[') => self.enter_normal(self.head),
            Key::Char('v') | Key::Char('V') => {
                let mode = if key == Key::Char('v') {
                    Mode::Visual
                } else {
                    Mode::VisualLine
                };
                if self.mode == mode {
                    return self.enter_normal(self.head);
                }
                self.mode = mode;
                Self::select(self.visual_selection(t))
            }
            Key::Char('o' | 'O') => {
                (self.anchor, self.head) = (self.head, self.anchor);
                Self::select(self.visual_selection(t))
            }
            Key::Char('d' | 'x') | Key::Delete => {
                self.operate(Operator::Delete, region, rope, start, host)
            }
            Key::Char('X' | 'D') => self.operate(Operator::Delete, rows, rope, start, host),
            Key::Char('c' | 's') => self.operate(Operator::Change, region, rope, start, host),
            Key::Char('C' | 'S' | 'R') => self.operate(Operator::Change, rows, rope, start, host),
            Key::Char('y') => self.operate(Operator::Yank, region, rope, start, host),
            Key::Char('Y') => self.operate(Operator::Yank, rows, rope, start, host),
            Key::Char(c @ ('p' | 'P')) => {
                let Some(register) = host.read_register() else {
                    return self.enter_normal(self.head);
                };
                let (applied, replaced) = operator::paste_over(rope, region, &register);
                let response = self.finish(applied, host);
                if c == 'p' {
                    host.write_register(replaced);
                }
                response
            }
            Key::Char('J') => {
                let (first, last) = (t.row(start), t.row(self.anchor.max(self.head)));
                match operator::join(rope, first, last.max(first + 1)) {
                    Some(applied) => self.finish(applied, host),
                    None => self.enter_normal(self.head),
                }
            }
            Key::Char(c @ ('~' | 'u' | 'U')) => {
                let range = match region {
                    Region::Chars(range) => range,
                    Region::Rows(first, last) => t.row_span(first, last),
                };
                let (range, text) = operator::rewrite(rope, range, |ch| match c {
                    'u' => ch.to_lowercase().collect(),
                    'U' => ch.to_uppercase().collect(),
                    _ => operator::toggle_case(ch),
                });
                let after = edited(rope, &range, &text);
                let caret = Text(&after).clamp(range.start);
                self.finish(edit_applied(range, text, caret), host)
            }
            Key::Char('r') => {
                self.pending.prefix = Some(Prefix::Replace);
                Self::wait()
            }
            Key::Char(c @ ('i' | 'a')) => {
                self.pending.prefix = Some(Prefix::Object { around: c == 'a' });
                Self::wait()
            }
            Key::Ctrl(_) => Response::Pass,
            _ => Self::wait(),
        }
    }

    fn visual_prefix(
        &mut self,
        prefix: Prefix,
        key: Key,
        rope: &Rope,
        host: &mut dyn Host,
    ) -> Response {
        let t = Text(rope);
        match (prefix, key) {
            (Prefix::Replace, Key::Char(c)) => {
                let range = match self.region(t) {
                    Region::Chars(range) => range,
                    Region::Rows(first, last) => t.row_span(first, last),
                };
                let (range, text) = operator::rewrite(rope, range, |_| c.to_string());
                let after = edited(rope, &range, &text);
                let caret = Text(&after).clamp(range.start);
                self.finish(edit_applied(range, text, caret), host)
            }
            (Prefix::Object { around }, Key::Char(target)) => {
                if let Some((range, rows)) = object(t, self.head, target, around)
                    && !range.is_empty()
                {
                    self.mode = if rows { Mode::VisualLine } else { Mode::Visual };
                    (self.anchor, self.head) = (range.start, t.prev(range.end));
                }
                self.pending = Default::default();
                Self::select(self.visual_selection(t))
            }
            _ => {
                let count = self.take_count();
                self.pending = Default::default();
                if let Some(motion) = self.prefixed_motion(prefix, key)
                    && let Some(head) = self.travel(motion, t, self.head, count, host)
                {
                    self.head = head;
                }
                Self::select(self.visual_selection(t))
            }
        }
    }

    fn region(&self, t: Text) -> Region {
        if self.mode == Mode::VisualLine {
            self.rows(t)
        } else {
            Region::Chars(self.visual_selection(t).range)
        }
    }

    fn rows(&self, t: Text) -> Region {
        Region::Rows(
            t.row(self.anchor.min(self.head)),
            t.row(self.anchor.max(self.head)),
        )
    }
}
