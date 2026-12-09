use super::text::Text;

fn pair_for(c: char) -> Option<(char, char)> {
    match c {
        '(' | ')' => Some(('(', ')')),
        '[' | ']' => Some(('[', ']')),
        '{' | '}' => Some(('{', '}')),
        _ => None,
    }
}

pub(super) fn matching_bracket(t: Text, from: usize) -> Option<usize> {
    let end = t.row_end(t.row(from));
    let mut at = from;
    while at < end && t.char_at(at).and_then(pair_for).is_none() {
        at = t.next(at);
    }
    let c = t.char_at(at)?;
    let (open, close) = pair_for(c)?;
    if c == open {
        closing(t, t.next(at), open, close)
    } else {
        opening(t, at, open, close)
    }
}

/// The unmatched `close` at or after `from`.
pub(super) fn closing(t: Text, from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = from;
    while let Some(c) = t.char_at(at) {
        if c == open {
            depth += 1;
        } else if c == close {
            if depth == 0 {
                return Some(at);
            }
            depth -= 1;
        }
        at = t.next(at);
    }
    None
}

/// The unmatched `open` before `from`.
pub(super) fn opening(t: Text, from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = from;
    while at > 0 {
        at = t.prev(at);
        let c = t.char_at(at)?;
        if c == close {
            depth += 1;
        } else if c == open {
            if depth == 0 {
                return Some(at);
            }
            depth -= 1;
        }
    }
    None
}
