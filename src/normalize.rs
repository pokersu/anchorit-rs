//! Shared text normalization for fuzzy alignment — the Rust port of anchorite's
//! `normalize.py`. Each char is NFKD-decomposed and reduced to `[a-z0-9]`.
//! Strict mode collapses non-alphanumeric runs to a single space; loose drops
//! them. Combining marks are zero-width.

use std::sync::OnceLock;

use regex::Regex;
use unicode_categories::UnicodeCategories;
use unicode_normalization::UnicodeNormalization;

use crate::alignment::{decode, encode, make_score_matrix};

pub const ALIGN_ALPHABET_STRICT: &str = "abcdefghijklmnopqrstuvwxyz0123456789 ";
pub const ALIGN_ALPHABET_LOOSE: &str = "abcdefghijklmnopqrstuvwxyz0123456789";

static SCORE_MATRIX_STRICT: OnceLock<Vec<Vec<i32>>> = OnceLock::new();
static SCORE_MATRIX_LOOSE: OnceLock<Vec<Vec<i32>>> = OnceLock::new();

static HTML_TAG: OnceLock<Regex> = OnceLock::new();
static MD_LINK: OnceLock<Regex> = OnceLock::new();

pub fn score_matrix_strict() -> &'static Vec<Vec<i32>> {
    SCORE_MATRIX_STRICT.get_or_init(|| make_score_matrix(ALIGN_ALPHABET_STRICT, 1, -1))
}

pub fn score_matrix_loose() -> &'static Vec<Vec<i32>> {
    SCORE_MATRIX_LOOSE.get_or_init(|| make_score_matrix(ALIGN_ALPHABET_LOOSE, 1, -1))
}

fn html_tag() -> &'static Regex {
    HTML_TAG.get_or_init(|| {
        Regex::new(r"(?s)<!--.*?-->|</?[A-Za-z][A-Za-z0-9:-]*(?:\s[^<>]*)?/?>").unwrap()
    })
}

fn md_link() -> &'static Regex {
    MD_LINK.get_or_init(|| Regex::new(r"\[([^\]\n]+)\]\(([^)\n]*)\)").unwrap())
}

/// The normalized byte sequence plus a source-offset map (length bytes+1, sentinel = source byte length).
pub struct NormalizedText {
    pub bytes: Vec<u8>,
    pub source_map: Vec<usize>,
    pub alphabet: &'static str,
}

impl NormalizedText {
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn text(&self) -> String {
        decode(&self.bytes, self.alphabet)
    }

    pub fn source_start(&self, i: usize) -> usize {
        self.source_map[i]
    }

    pub fn source_end(&self, i: usize) -> usize {
        self.source_map[i]
    }
}

/// NFKD-decompose a char and return the lowercase ASCII-alphanumeric letters.
pub fn nfkd_alnum(c: char) -> String {
    let mut out = String::new();
    for d in c.nfkd() {
        let lower = d.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
        }
    }
    out
}

/// Sorted, merged byte spans whose content is zero-width for alignment:
/// HTML comments/tags and the wrapper portions of inline Markdown links.
pub fn strip_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for m in html_tag().find_iter(text) {
        spans.push((m.start(), m.end()));
    }
    for caps in md_link().captures_iter(text) {
        let whole = caps.get(0).unwrap();
        let inner = caps.get(1).unwrap();
        spans.push((whole.start(), inner.start())); // leading '['
        spans.push((inner.end(), whole.end())); // trailing '](url)'
    }
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in spans {
        if let Some(last) = merged.last_mut() {
            if last.1 >= s {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

pub fn strict(source: &str) -> NormalizedText {
    strict_html(source, false)
}

pub fn strict_html(source: &str, strip_html: bool) -> NormalizedText {
    let skip_spans = if strip_html { strip_spans(source) } else { Vec::new() };
    let mut skip_idx = 0;
    let mut out = String::new();
    let mut map: Vec<usize> = Vec::new();
    let mut pending_space = false;

    let mut i = 0usize;
    while i < source.len() {
        if skip_idx < skip_spans.len() && i == skip_spans[skip_idx].0 {
            i = skip_spans[skip_idx].1;
            skip_idx += 1;
            continue;
        }
        let c = source[i..].chars().next().unwrap();
        for d in c.nfkd() {
            let lower = d.to_ascii_lowercase();
            if lower.is_ascii_alphanumeric() {
                out.push(lower);
                map.push(i);
                pending_space = false;
            } else if !d.is_mark() {
                if !pending_space && !out.is_empty() {
                    out.push(' ');
                    map.push(i);
                    pending_space = true;
                }
            }
            // combining marks are zero-width
        }
        i += c.len_utf8();
    }

    let mut m = map;
    m.push(source.len());
    NormalizedText {
        bytes: encode(&out, ALIGN_ALPHABET_STRICT),
        source_map: m,
        alphabet: ALIGN_ALPHABET_STRICT,
    }
}

pub fn loose(source: &str) -> NormalizedText {
    loose_html(source, false)
}

pub fn loose_html(source: &str, strip_html: bool) -> NormalizedText {
    let skip_spans = if strip_html { strip_spans(source) } else { Vec::new() };
    let mut skip_idx = 0;
    let mut out = String::new();
    let mut map: Vec<usize> = Vec::new();

    let mut i = 0usize;
    while i < source.len() {
        if skip_idx < skip_spans.len() && i == skip_spans[skip_idx].0 {
            i = skip_spans[skip_idx].1;
            skip_idx += 1;
            continue;
        }
        let c = source[i..].chars().next().unwrap();
        for d in c.nfkd() {
            let lower = d.to_ascii_lowercase();
            if lower.is_ascii_alphanumeric() {
                out.push(lower);
                map.push(i);
            }
        }
        i += c.len_utf8();
    }

    let mut m = map;
    m.push(source.len());
    NormalizedText {
        bytes: encode(&out, ALIGN_ALPHABET_LOOSE),
        source_map: m,
        alphabet: ALIGN_ALPHABET_LOOSE,
    }
}

/// Trim leading/trailing spaces (anchorite's `_NormalizedSpan._trim`).
pub fn trim(nt: &NormalizedText) -> NormalizedText {
    let space = ALIGN_ALPHABET_STRICT.find(' ').unwrap() as u8;
    let mut left = 0;
    while left < nt.bytes.len() && nt.bytes[left] == space {
        left += 1;
    }
    let mut right = 0;
    while right < nt.bytes.len() - left && nt.bytes[nt.bytes.len() - 1 - right] == space {
        right += 1;
    }
    let new_len = nt.bytes.len() - left - right;
    let new_bytes = nt.bytes[left..left + new_len].to_vec();
    let new_map = if right == 0 {
        nt.source_map[left..].to_vec()
    } else {
        nt.source_map[left..nt.source_map.len() - right].to_vec()
    };
    NormalizedText {
        bytes: new_bytes,
        source_map: new_map,
        alphabet: nt.alphabet,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_lowercases_and_collapses() {
        assert_eq!(strict("Hello,  World!").text(), "hello world ");
        assert_eq!(trim(&strict("Hello,  World!")).text(), "hello world");
    }

    #[test]
    fn nfkd_decomposes() {
        assert_eq!(strict("Töpf").text(), "topf");
        assert_eq!(strict("ﬁle").text(), "file");
        assert_eq!(strict("²").text(), "2");
    }

    #[test]
    fn combining_mark_zero_width() {
        assert_eq!(strict("ö").text(), "o");
        assert_eq!(strict("o\u{0308}").text(), "o");
    }

    #[test]
    fn cjk_drops() {
        assert_eq!(strict("你好世界").text(), "");
        assert_eq!(trim(&strict("你a好b世")).text(), "a b");
    }

    #[test]
    fn strip_html_sup() {
        assert_eq!(strict_html("Author<sup>1</sup>", true).text(), "author1");
    }

    #[test]
    fn strip_html_md_link() {
        assert_eq!(strict_html("[hello](https://x.org)", true).text(), "hello");
        assert_eq!(strict("[hello](https://x.org)").text(), "hello https x org ");
    }

    #[test]
    fn strip_html_comment() {
        assert_eq!(strict_html("<!--page-->\nHello", true).text(), "hello");
    }

    #[test]
    fn strip_spans_html() {
        assert_eq!(
            strip_spans("Author<sup>1</sup>"),
            vec![(6, 11), (12, 18)]
        );
    }

    #[test]
    fn strip_spans_link() {
        assert_eq!(strip_spans("[hello](https://x.org)"), vec![(0, 1), (6, 22)]);
    }

    #[test]
    fn loose_drops_spaces() {
        assert_eq!(loose("C A S E  R E P O R T").text(), "casereport");
    }
}
