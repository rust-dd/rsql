use super::bracket::{closing, opening};
use super::text::{Class, Text, class, is_blank};
use std::ops::Range;

/// The range a text object such as `iw` or `a(` covers around `at`, and whether it is whole rows.
pub(super) fn object(
    t: Text,
    at: usize,
    target: char,
    around: bool,
) -> Option<(Range<usize>, bool)> {
    let charwise = |range: Option<Range<usize>>| range.map(|range| (range, false));
    match target {
        'w' => charwise(word(t, at, false, around)),
        'W' => charwise(word(t, at, true, around)),
        '"' | '\'' | '`' => charwise(quoted(t, at, target, around)),
        '(' | ')' | 'b' => pair(t, at, '(', ')', around),
        '[' | ']' => pair(t, at, '[', ']', around),
        '{' | '}' | 'B' => pair(t, at, '{', '}', around),
        '<' | '>' => pair(t, at, '<', '>', around),
        _ => None,
    }
}

fn word(t: Text, at: usize, big: bool, around: bool) -> Option<Range<usize>> {
    let row = t.row(at);
    let (start, end) = (t.row_start(row), t.row_end(row));
    if at >= end {
        return None;
    }
    let kind = class(t.char_at(at)?, big);
    let same = |offset: usize| t.char_at(offset).is_some_and(|c| class(c, big) == kind);
    let mut first = at;
    while first > start && same(t.prev(first)) {
        first = t.prev(first);
    }
    let mut last = t.next(at);
    while last < end && same(last) {
        last = t.next(last);
    }
    if !around {
        return Some(first..last);
    }
    if kind == Class::Blank {
        if let Some(c) = t.char_at(last).filter(|_| last < end) {
            let next = class(c, big);
            while last < end && t.char_at(last).is_some_and(|c| class(c, big) == next) {
                last = t.next(last);
            }
        }
        return Some(first..last);
    }
    let mut trailing = last;
    while trailing < end && t.char_at(trailing).is_some_and(is_blank) {
        trailing = t.next(trailing);
    }
    if trailing > last {
        return Some(first..trailing);
    }
    while first > start && t.char_at(t.prev(first)).is_some_and(is_blank) {
        first = t.prev(first);
    }
    Some(first..last)
}

fn quoted(t: Text, at: usize, quote: char, around: bool) -> Option<Range<usize>> {
    let row = t.row(at);
    let (start, end) = (t.row_start(row), t.row_end(row));
    let mut quotes = vec![];
    let mut offset = start;
    while offset < end {
        if t.char_at(offset) == Some(quote) {
            quotes.push(offset);
        }
        offset = t.next(offset);
    }
    let pairs = quotes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[open, close]| (open, close));
    let (open, close) = match quotes.iter().position(|&q| q == at) {
        Some(index) if index % 2 == 0 => (*quotes.get(index)?, *quotes.get(index + 1)?),
        Some(index) => (quotes[index - 1], quotes[index]),
        None => pairs
            .clone()
            .find(|&(open, close)| open < at && at < close)
            .or_else(|| pairs.clone().find(|&(open, _)| open > at))?,
    };
    if !around {
        return Some(t.next(open)..close);
    }
    let (mut first, mut last) = (open, t.next(close));
    let trailing_start = last;
    while last < end && t.char_at(last).is_some_and(is_blank) {
        last = t.next(last);
    }
    if last == trailing_start {
        while first > start && t.char_at(t.prev(first)).is_some_and(is_blank) {
            first = t.prev(first);
        }
    }
    Some(first..last)
}

fn pair(t: Text, at: usize, open: char, close: char, around: bool) -> Option<(Range<usize>, bool)> {
    let first = if t.char_at(at) == Some(open) {
        at
    } else {
        opening(t, at, open, close)?
    };
    let last = closing(t, t.next(first), open, close)?;
    if around {
        return Some((first..t.next(last), false));
    }
    let mut inner = t.next(first)..last;
    // Brackets on their own lines leave the rows between them, as Vim does.
    if t.char_at(inner.start) != Some('\n') {
        return Some((inner, false));
    }
    inner.start = t.next(inner.start);
    let close_row = t.row(last);
    let rows = t.indent_end(close_row) == last && t.row(inner.start) < close_row;
    if rows {
        inner.end = t.row_start(close_row);
    }
    Some((inner, rows))
}
