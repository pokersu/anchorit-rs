//! Markdown utilities: marker renumbering and fine-grained segment parsing —
//! the Rust port of anchorite's `markdown.py` + `md_segments.py`.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::{Captures, Regex};

use crate::model::MarkdownSegment;

const SUPERSCRIPT_DIGITS: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹";

const ABBREVIATIONS: &[&str] = &[
    "al", "fig", "figs", "eq", "eqs", "vs", "etc", "dr", "mr", "mrs", "ms", "prof",
    "inc", "ltd", "co", "jr", "sr", "jan", "feb", "mar", "apr", "jun", "jul", "aug",
    "sep", "oct", "nov", "dec", "vol", "no", "pp", "p", "ed", "eds", "ref", "refs",
    "approx", "dept", "est", "max", "min", "cf", "viz",
];

fn sent_end_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"[.!?][{SUPERSCRIPT_DIGITS}]*(?:\s+\d[\d,\-]*)?\s+([A-Z])"
        ))
        .unwrap()
    })
}

fn comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap())
}

fn page_marker_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<!--page-->").unwrap())
}

fn list_item_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(\s{0,3}(?:[-*+]|\d+[.)]) )").unwrap())
}

fn super_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!("^[{SUPERSCRIPT_DIGITS}]")).unwrap())
}

fn word_at_end_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(r"([a-zA-Z]+)[{SUPERSCRIPT_DIGITS}0-9,\-]*$")).unwrap()
    })
}

fn table_sep_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*\|[-:\s|]+\|\s*$").unwrap())
}

fn table_figure_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<!--(table|figure)-->").unwrap())
}

/// Renumber `<!--table-->`/`<!--figure-->` markers across chunks.
pub fn renumber_markers(chunks: &[String]) -> Vec<String> {
    let mut counters: HashMap<String, i32> = HashMap::new();
    chunks
        .iter()
        .map(|chunk| {
            table_figure_re()
                .replace_all(chunk, |caps: &Captures| {
                    let kind = caps[1].to_string();
                    let c = counters.entry(kind.clone()).or_insert(0);
                    *c += 1;
                    format!("<!--{kind}: {c}-->")
                })
                .to_string()
        })
        .collect()
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut prev = 0usize;
    for caps in sent_end_re().captures_iter(text) {
        let upper = caps.get(1).unwrap();
        let m_end = upper.start(); // look-ahead position (uppercase not consumed)
        let before = &text[prev..caps.get(0).unwrap().start()];
        let mut skip = false;
        if let Some(wm) = word_at_end_re().captures(before) {
            let word = wm[1].to_lowercase();
            if word.len() == 1 || ABBREVIATIONS.contains(&word.as_str()) {
                skip = true;
            }
        }
        if skip {
            continue;
        }
        let sent = text[prev..m_end].trim();
        if !sent.is_empty() {
            sentences.push(sent.to_string());
        }
        prev = m_end;
    }
    let remaining = text[prev..].trim();
    if !remaining.is_empty() {
        sentences.push(remaining.to_string());
    }
    if sentences.is_empty() {
        vec![text.to_string()]
    } else {
        sentences
    }
}

fn segments_from_block(
    block_text: &str,
    page: Option<i32>,
    md_start: usize,
    md_end: usize,
) -> Vec<MarkdownSegment> {
    let text = block_text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let seg = |t: &str| MarkdownSegment {
        text: t.trim().to_string(),
        page,
        md_start,
        md_end,
    };

    let lines: Vec<&str> = text.lines().collect();
    let non_empty: Vec<&str> = lines.iter().copied().filter(|l| !l.trim().is_empty()).collect();
    let super_count = non_empty
        .iter()
        .filter(|l| super_prefix_re().is_match(l.trim()))
        .count();
    let is_affiliation = non_empty.len() > 1 && super_count * 2 >= non_empty.len();

    if text.starts_with('#') {
        let heading = seg(lines[0]);
        let rest = lines[1..].join("\n").trim().to_string();
        if rest.is_empty() {
            vec![heading]
        } else {
            let mut out = vec![heading];
            out.extend(segments_from_block(&rest, page, md_start, md_end));
            out
        }
    } else if text.starts_with('>') {
        let mut results = Vec::new();
        for raw in text.lines() {
            let stripped = raw.trim_start_matches('>').trim_start().to_string();
            if stripped.is_empty() {
                continue;
            }
            if list_item_re().is_match(&stripped) {
                results.push(seg(&stripped));
            } else {
                results.extend(split_sentences(&stripped).iter().map(|s| seg(s)));
            }
        }
        results
    } else if list_item_re().is_match(lines[0]) {
        let mut items = Vec::new();
        let mut current: Vec<String> = Vec::new();
        for line in &lines {
            if list_item_re().is_match(line) {
                if !current.is_empty() {
                    items.push(current.join(" "));
                }
                current = vec![line.to_string()];
            } else if !line.trim().is_empty() {
                current.push(line.trim().to_string());
            }
        }
        if !current.is_empty() {
            items.push(current.join(" "));
        }
        items.into_iter().filter(|i| !i.trim().is_empty()).map(|i| seg(&i)).collect()
    } else if is_affiliation {
        non_empty.iter().map(|l| seg(l)).collect()
    } else if lines[0].contains('|') {
        let mut results = Vec::new();
        for line in &lines {
            if table_sep_re().is_match(line) {
                continue;
            }
            let cells: Vec<&str> = line.trim().trim_matches('|').split('|').collect();
            for c in cells {
                if !c.trim().is_empty() {
                    results.push(seg(c.trim()));
                }
            }
        }
        results
    } else {
        split_sentences(text).iter().map(|s| seg(s)).collect()
    }
}

/// Parse Markdown into fine-grained segments (anchorite's `parse_markdown_segments`).
pub fn parse_markdown_segments(markdown: &str) -> Vec<MarkdownSegment> {
    let normalized = markdown
        .replace("<!--page-->", "\n\n<!--page-->\n\n");
    let has_markers = page_marker_re().is_match(&normalized);

    let mut segments = Vec::new();
    let mut marker_page: i32 = -1;
    let mut block_start = 0usize;

    for block in normalized.split("\n\n") {
        let md_start = block_start;
        let md_end = block_start + block.len();
        block_start = md_end + 2; // "\n\n"

        for _ in page_marker_re().find_iter(block) {
            marker_page += 1;
        }

        let page = if has_markers {
            if marker_page < 0 {
                continue;
            }
            Some(marker_page)
        } else {
            None
        };

        let text = comment_re().replace_all(block, "").trim().to_string();
        segments.extend(segments_from_block(&text, page, md_start, md_end));
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renumber() {
        let out = renumber_markers(&["See <!--table-->. And <!--figure--> and <!--table-->.".to_string()]);
        assert_eq!(out, vec!["See <!--table: 1-->. And <!--figure: 1--> and <!--table: 2-->."]);
    }

    #[test]
    fn parse_sentences() {
        let segs = parse_markdown_segments("First sentence. Second sentence!\n\nThird sentence here.");
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].text, "First sentence.");
        assert_eq!(segs[1].text, "Second sentence!");
        assert_eq!(segs[2].text, "Third sentence here.");
    }

    #[test]
    fn parse_heading() {
        let segs = parse_markdown_segments("# Heading text\n\nBody paragraph one.");
        assert_eq!(segs[0].text, "# Heading text");
        assert_eq!(segs[1].text, "Body paragraph one.");
    }

    #[test]
    fn parse_page_markers() {
        let segs = parse_markdown_segments(
            "Dropped content\n\n<!--page-->\n\nPage one text.\n\n<!--page-->\n\nPage two text.",
        );
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "Page one text.");
        assert_eq!(segs[0].page, Some(0));
        assert_eq!(segs[1].text, "Page two text.");
        assert_eq!(segs[1].page, Some(1));
    }

    #[test]
    fn parse_list() {
        let segs = parse_markdown_segments("- item one\n- item two\n  continued");
        assert_eq!(segs[0].text, "- item one");
        assert_eq!(segs[1].text, "- item two continued");
    }
}
