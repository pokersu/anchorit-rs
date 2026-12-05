//! Quote resolution back to source locations — the Rust port of anchorite's
//! `resolve`, `resolve_quote`, `is_quote_grounded`, and `locate_quote_span`.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::alignment::{
    decode, encode, local_align, local_align_unicode_masked, make_score_matrix, Alignment,
    FragmentType,
};
use crate::annotate::strip;
use crate::model::{Location, Span, SpanAnchor, ValidationSpan};
use crate::normalize::{strict_html, NormalizedText, ALIGN_ALPHABET_STRICT};

const GAP_OPEN: i32 = -2;
const GAP_EXTEND: i32 = -2;
const MIN_SCORE: i32 = 15;
const WARN_COVERAGE: f64 = 0.5;
const FAIL_COVERAGE: f64 = 0.3;

/// Mask sentinel for unicode sequences (far above any Unicode code point).
const MASK_CP: u32 = u32::MAX;

fn mask_byte() -> u8 {
    ALIGN_ALPHABET_STRICT.len() as u8
}

fn mask_matrix() -> &'static Vec<Vec<i32>> {
    static M: OnceLock<Vec<Vec<i32>>> = OnceLock::new();
    M.get_or_init(|| {
        let alphabet = format!("{ALIGN_ALPHABET_STRICT}#");
        let mut m = make_score_matrix(&alphabet, 1, -1);
        let mask = alphabet.len() - 1;
        for i in 0..m.len() {
            m[mask][i] = -100;
            m[i][mask] = -100;
        }
        m
    })
}

/// Dual-path alignment sequence: ASCII uses the dense byte matrix, non-ASCII
/// uses Unicode code points with rule scoring (masked positions score -100).
#[derive(Clone)]
enum RSeq {
    Ascii(Vec<u8>),
    Unicode(Vec<u32>),
}

impl RSeq {
    fn from_chars(chars: &[char]) -> RSeq {
        if chars.iter().all(|c| c.is_ascii()) {
            RSeq::Ascii(encode(&chars.iter().collect::<String>(), ALIGN_ALPHABET_STRICT))
        } else {
            RSeq::Unicode(chars.iter().map(|c| *c as u32).collect())
        }
    }

    fn len(&self) -> usize {
        match self {
            RSeq::Ascii(v) => v.len(),
            RSeq::Unicode(v) => v.len(),
        }
    }

    fn all_masked(&self) -> bool {
        match self {
            RSeq::Ascii(v) => v.iter().all(|&x| x == mask_byte()),
            RSeq::Unicode(v) => v.iter().all(|&x| x == MASK_CP),
        }
    }

    fn mask_range(&mut self, start: usize, len: usize) {
        match self {
            RSeq::Ascii(v) => {
                let mb = mask_byte();
                for i in start..start + len {
                    v[i] = mb;
                }
            }
            RSeq::Unicode(v) => {
                for i in start..start + len {
                    v[i] = MASK_CP;
                }
            }
        }
    }

    fn as_cp(&self) -> Vec<u32> {
        match self {
            RSeq::Ascii(v) => decode(v, ALIGN_ALPHABET_STRICT)
                .chars()
                .map(|c| c as u32)
                .collect(),
            RSeq::Unicode(v) => v.clone(),
        }
    }

    fn is_space(&self, i: usize) -> bool {
        match self {
            RSeq::Ascii(v) => v[i] == ALIGN_ALPHABET_STRICT.find(' ').unwrap() as u8,
            RSeq::Unicode(v) => v[i] == ' ' as u32,
        }
    }
}

fn local_align_rseq(text: &RSeq, query: &RSeq) -> Alignment {
    match (text, query) {
        (RSeq::Ascii(t), RSeq::Ascii(q)) => local_align(t, q, mask_matrix(), GAP_OPEN, GAP_EXTEND),
        _ => {
            let t = text.as_cp();
            let q = query.as_cp();
            local_align_unicode_masked(&t, &q, GAP_OPEN, GAP_EXTEND)
        }
    }
}

fn collect_overlapping(
    text_start: usize,
    text_end: usize,
    validation_map: &[ValidationSpan],
    found: &mut Vec<Location>,
) {
    for v in validation_map {
        if v.start >= text_end {
            break;
        }
        if v.end > text_start {
            found.push(v.location.clone());
        }
    }
}

fn process_alignment(
    aln: &Alignment,
    norm_text: &NormalizedText,
    validation_map: &[ValidationSpan],
    current: &mut RSeq,
    found: &mut Vec<Location>,
) -> usize {
    let mut matched = 0;
    for f in &aln.fragments {
        if f.fragment_type == FragmentType::BGap {
            continue;
        }
        current.mask_range(f.sb_start as usize, f.len as usize);
        if f.fragment_type == FragmentType::Match {
            collect_overlapping(
                norm_text.source_start(f.sa_start as usize),
                norm_text.source_start((f.sa_start + f.len) as usize),
                validation_map,
                found,
            );
            matched += f.len as usize;
        } else {
            matched += f.len as usize;
        }
    }
    matched
}

fn fuzzy_resolve_quote(
    norm_text: &NormalizedText,
    validation_map: &[ValidationSpan],
    quote: &str,
) -> Vec<Location> {
    let clean = quote.trim();
    if clean.is_empty() {
        return Vec::new();
    }
    let norm_quote = strict_html(clean, true);
    if norm_quote.is_empty() {
        return Vec::new();
    }

    let text_seq = RSeq::from_chars(&norm_text.chars);
    let mut current = RSeq::from_chars(&norm_quote.chars);
    let total_len = current.len();

    let mut found: Vec<Location> = Vec::new();
    let mut matched_len = 0usize;

    for _ in 0..10 {
        if current.all_masked() {
            break;
        }
        let aln = local_align_rseq(&text_seq, &current);
        if aln.score < MIN_SCORE {
            break;
        }
        let matched = process_alignment(&aln, norm_text, validation_map, &mut current, &mut found);
        if matched == 0 {
            break;
        }
        matched_len += matched;
    }

    if (matched_len as f64) < total_len as f64 * WARN_COVERAGE
        && (matched_len as f64) < total_len as f64 * FAIL_COVERAGE
    {
        return Vec::new();
    }
    found.sort_by_key(|l| crate::annotate::encode_location(l));
    found.dedup();
    found
}

/// Resolve quotes against annotated Markdown (anchorite's `resolve`).
pub fn resolve(annotated: &str, quotes: &[&str]) -> HashMap<String, Vec<Location>> {
    let stripped = strip(annotated);
    let norm_text = strict_html(&stripped.plain_text, true);
    let mut result = HashMap::new();
    for q in quotes {
        result.insert(
            q.to_string(),
            fuzzy_resolve_quote(&norm_text, &stripped.validation_map, q),
        );
    }
    result
}

/// Boolean grounding check (anchorite's `is_quote_grounded`).
pub fn is_quote_grounded(text: &str, quote: &str) -> bool {
    is_quote_grounded_with(text, quote, MIN_SCORE, FAIL_COVERAGE)
}

pub fn is_quote_grounded_with(text: &str, quote: &str, min_score: i32, fail_coverage: f64) -> bool {
    let clean = quote.trim();
    if clean.is_empty() {
        return false;
    }
    let norm_quote = strict_html(clean, true);
    if norm_quote.is_empty() {
        return false;
    }
    let norm_text = strict_html(text, true);
    if norm_text.is_empty() {
        return false;
    }

    let text_seq = RSeq::from_chars(&norm_text.chars);
    let mut current = RSeq::from_chars(&norm_quote.chars);
    let total_len = current.len();
    let mut matched_len = 0usize;

    for _ in 0..10 {
        if current.all_masked() {
            break;
        }
        let aln = local_align_rseq(&text_seq, &current);
        let q_start = aln.b_start();
        let q_end = aln.b_end();
        if aln.score < min_score || q_start >= q_end {
            break;
        }
        current.mask_range(q_start as usize, (q_end - q_start) as usize);
        matched_len += (q_end - q_start) as usize;
    }
    (matched_len as f64) >= total_len as f64 * fail_coverage
}

/// Locate a quote's `[start, end)` span (anchorite's `locate_quote_span`).
pub fn locate_quote_span(text: &str, quote: &str) -> Option<Span> {
    locate_quote_span_with(text, quote, MIN_SCORE, WARN_COVERAGE, FAIL_COVERAGE)
}

pub fn locate_quote_span_with(
    text: &str,
    quote: &str,
    min_score: i32,
    warn_coverage: f64,
    fail_coverage: f64,
) -> Option<Span> {
    let clean = quote.trim();
    if clean.is_empty() {
        return None;
    }
    let norm_quote = strict_html(clean, true);
    if norm_quote.is_empty() {
        return None;
    }
    let norm_text = strict_html(text, true);
    if norm_text.is_empty() {
        return None;
    }

    let text_seq = RSeq::from_chars(&norm_text.chars);
    let quote_seq = RSeq::from_chars(&norm_quote.chars);
    let aln = local_align_rseq(&text_seq, &quote_seq);
    let ref_start = aln.a_start();
    let ref_end = aln.a_end();
    if aln.score < min_score || ref_start >= ref_end {
        return None;
    }
    let q_start = aln.b_start();
    let q_end = aln.b_end();
    let matched_len = (q_end - q_start) as usize;
    let total_len = norm_quote.len();
    if (matched_len as f64) < total_len as f64 * warn_coverage
        && (matched_len as f64) < total_len as f64 * fail_coverage
    {
        return None;
    }
    Some(Span::new(
        norm_text.source_start(ref_start as usize),
        norm_text.source_start(ref_end as usize),
    ))
}

/// Resolve a quote against stored SpanAnchors (anchorite's `resolve_quote`).
pub fn resolve_quote(
    markdown: &str,
    spans: &[SpanAnchor],
    quote: &str,
) -> Vec<Location> {
    resolve_quote_with(markdown, spans, quote, MIN_SCORE, WARN_COVERAGE, FAIL_COVERAGE)
}

pub fn resolve_quote_with(
    markdown: &str,
    spans: &[SpanAnchor],
    quote: &str,
    min_score: i32,
    warn_coverage: f64,
    fail_coverage: f64,
) -> Vec<Location> {
    let clean = quote.trim();
    if clean.is_empty() {
        return Vec::new();
    }
    let norm_quote = strict_html(clean, true);
    if norm_quote.is_empty() {
        return Vec::new();
    }
    let norm_text = strict_html(markdown, true);

    let mut sorted_spans: Vec<&SpanAnchor> = spans.iter().collect();
    sorted_spans.sort_by_key(|s| s.span.start);
    let span_starts: Vec<usize> = sorted_spans.iter().map(|s| s.span.start).collect();
    let mut max_end_prefix: Vec<usize> = Vec::with_capacity(sorted_spans.len());
    let mut running = 0usize;
    for sa in &sorted_spans {
        running = running.max(sa.span.end);
        max_end_prefix.push(running);
    }

    let text_seq = RSeq::from_chars(&norm_text.chars);
    let mut current = RSeq::from_chars(&norm_quote.chars);
    let total_len = current.len();

    let mut found: Vec<Location> = Vec::new();
    let mut matched_len = 0usize;

    for _ in 0..10 {
        if current.all_masked() {
            break;
        }
        let aln = local_align_rseq(&text_seq, &current);
        if aln.score < min_score {
            break;
        }
        let mut matched_any = false;
        for f in &aln.fragments {
            if f.fragment_type == FragmentType::BGap {
                continue;
            }
            current.mask_range(f.sb_start as usize, f.len as usize);
            matched_len += f.len as usize;
            matched_any = true;
            if f.fragment_type == FragmentType::Match {
                let mut ms = f.sa_start as usize;
                let mut me = (f.sa_start + f.len) as usize;
                while ms < me && text_seq.is_space(ms) {
                    ms += 1;
                }
                while me > ms && text_seq.is_space(me - 1) {
                    me -= 1;
                }
                if ms >= me {
                    continue;
                }
                let text_start = norm_text.source_start(ms);
                let text_end = norm_text.source_start(me);
                let hi = span_starts.partition_point(|&s| s < text_end);
                let lo = max_end_prefix.partition_point(|&e| e <= text_start);
                for sa in &sorted_spans[lo..hi] {
                    if sa.span.end > text_start {
                        found.push(sa.box_.clone());
                    }
                }
            }
        }
        if !matched_any {
            break;
        }
    }

    if (matched_len as f64) < total_len as f64 * warn_coverage
        && (matched_len as f64) < total_len as f64 * fail_coverage
    {
        return Vec::new();
    }
    found.sort_by_key(|l| crate::annotate::encode_location(l));
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bbox(top: i32, left: i32, bottom: i32, right: i32) -> Location {
        Location::BBox { top, left, bottom, right }
    }

    #[test]
    fn empty_quote_ungrounded() {
        assert!(!is_quote_grounded("text", ""));
        assert!(resolve_quote("text", &[], "").is_empty());
    }

    #[test]
    fn grounded_long_quote() {
        let text = "The quick brown fox jumps over the lazy dog";
        assert!(is_quote_grounded(text, "quick brown fox jumps"));
    }

    #[test]
    fn short_quote_below_min_score() {
        // 12 chars < MIN_SCORE=15
        assert!(!is_quote_grounded("Edwin Hubble was here", "Edwin Hubble"));
    }

    #[test]
    fn locate_span() {
        let text = "The quick brown fox jumps over the lazy dog";
        let span = locate_quote_span(text, "quick brown fox").unwrap();
        assert!(span.start < span.end && span.end <= text.len());
    }

    #[test]
    fn resolve_quote_basic() {
        let spans = vec![
            SpanAnchor { span: Span::new(0, 25), page: 0, box_: bbox(10, 10, 20, 20) },
            SpanAnchor { span: Span::new(25, 44), page: 1, box_: bbox(30, 30, 40, 40) },
        ];
        let locs = resolve_quote("quick brown fox jumps", &spans, "quick brown fox");
        assert_eq!(locs, vec![bbox(10, 10, 20, 20)]);
    }

    #[test]
    fn unicode_quote_grounded() {
        assert!(is_quote_grounded_with("敏捷的棕色狐狸跳过了懒狗", "棕色狐狸跳过", 3, 0.3));
    }

    #[test]
    fn unicode_locate_span() {
        let text = "敏捷的棕色狐狸跳过了懒狗";
        let span = locate_quote_span_with(text, "棕色狐狸跳过", 3, 0.5, 0.3).unwrap();
        assert!(span.start < span.end && span.end <= text.len());
    }
}
