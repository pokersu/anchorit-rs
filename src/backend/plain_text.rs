//! Plain-text backend: character-offset ranges.

use crate::model::{Location, TextUnit};

fn add_fragment(
    units: &mut Vec<TextUnit>,
    text: &str,
    from: usize,
    to: usize,
    order: i32,
) -> i32 {
    let mut leading = from;
    while leading < to && text[leading..].chars().next().unwrap().is_whitespace() {
        leading += text[leading..].chars().next().unwrap().len_utf8();
    }
    let mut trailing = to;
    while trailing > leading {
        let c = text[..trailing].chars().next_back().unwrap();
        if c.is_whitespace() {
            trailing -= c.len_utf8();
        } else {
            break;
        }
    }
    if leading >= trailing {
        return 0;
    }
    units.push(TextUnit::new(
        text[leading..trailing].to_string(),
        Location::Offset { start: leading, end: trailing },
        order,
    ));
    1
}

/// One unit per non-blank line.
pub fn from_lines(text: &str) -> Vec<TextUnit> {
    let mut units = Vec::new();
    let mut order = 0;
    let mut line_start = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i <= text.len() {
        let eol = i == text.len() || bytes[i] == b'\n' || bytes[i] == b'\r';
        if !eol {
            i += 1;
            continue;
        }
        order += add_fragment(&mut units, text, line_start, i, order);
        if i < text.len() && bytes[i] == b'\r' && i + 1 < text.len() && bytes[i + 1] == b'\n' {
            i += 1;
        }
        line_start = i + 1;
        i += 1;
    }
    units
}

/// One unit per blank-line-delimited paragraph.
pub fn from_paragraphs(text: &str) -> Vec<TextUnit> {
    let mut units = Vec::new();
    let mut order = 0;
    let mut start = 0usize;
    let mut i = 0usize;
    let bytes = text.as_bytes();
    let n = text.len();
    while i < n {
        let mut line_end = i;
        while line_end < n && bytes[line_end] != b'\n' && bytes[line_end] != b'\r' {
            line_end += 1;
        }
        let mut next = line_end;
        if line_end < n {
            next = line_end + 1;
            if bytes[line_end] == b'\r' && next < n && bytes[next] == b'\n' {
                next += 1;
            }
        }
        let line_blank = text[i..line_end].trim().is_empty();
        let para_blank = text[start..i].trim().is_empty();
        if line_blank && !para_blank {
            order += add_fragment(&mut units, text, start, i, order);
            start = next;
        }
        i = next;
    }
    if start < n && !text[start..n].trim().is_empty() {
        add_fragment(&mut units, text, start, n, order);
    }
    units
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_lines_basic() {
        let units = from_lines("hello\nworld");
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].text, "hello");
        assert_eq!(units[0].location, Location::Offset { start: 0, end: 5 });
        assert_eq!(units[1].location, Location::Offset { start: 6, end: 11 });
    }

    #[test]
    fn from_lines_skips_blank() {
        let units = from_lines("  hello  \n\n  world");
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].text, "hello");
    }
}
