//! Iterative Smith-Waterman alignment of source units onto a Markdown string —
//! the Rust port of anchorite's `bbox_alignment.py` `align_anchors`.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use regex::Regex;

use crate::alignment::{
    encode, local_global_align, local_global_align_unicode, top_k_ungapped_local_align,
    top_k_ungapped_local_align_unicode, Alignment,
};
use crate::model::{Anchor, Span, TextUnit};
use crate::normalize::{score_matrix_strict, strict, trim, ALIGN_ALPHABET_STRICT};

const GAP_OPEN: i32 = -2;
const GAP_EXTEND: i32 = -2;
const MATCH_FRACTION: f64 = 0.9;
const NEW_COVERAGE_FRACTION: f64 = 0.9;

static PAGE_MARKER: OnceLock<Regex> = OnceLock::new();
fn page_marker() -> &'static Regex {
    PAGE_MARKER.get_or_init(|| Regex::new(r"<!-{2,3}.*?>").unwrap())
}

/// A source unit aligned to a character range in the derived text.
#[derive(Debug, Clone, PartialEq)]
pub struct AlignedSpan {
    pub unit: TextUnit,
    pub start: usize,
    pub end: usize,
    pub score: i32,
    pub coverage: f64,
}

#[derive(Clone)]
struct AnchorFragment {
    unit: TextUnit,
    normalized: Vec<char>,
}

impl AnchorFragment {
    fn len(&self) -> usize {
        self.normalized.len()
    }
}

// Value equality on the unit only (mirrors anchorite's set deduplication).
impl PartialEq for AnchorFragment {
    fn eq(&self, other: &Self) -> bool {
        self.unit == other.unit
    }
}
impl Eq for AnchorFragment {}
impl Hash for AnchorFragment {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.unit.hash(state);
    }
}

#[derive(Clone)]
struct DocumentFragment {
    normalized: Vec<char>,
    normalized_to_source: Vec<usize>,
    order_start: i32,
    order_end: i32,
}

impl DocumentFragment {
    fn len(&self) -> usize {
        self.normalized.len()
    }
}

// Dual-path alignment: ASCII uses the dense byte matrix (1:1 with the original),
// any non-ASCII sequence switches to Unicode code points with rule scoring.
fn align_local_global(a: &[char], b: &[char]) -> Alignment {
    let a_ascii = a.iter().all(|c| c.is_ascii());
    let b_ascii = b.iter().all(|c| c.is_ascii());
    if a_ascii && b_ascii {
        let ea = encode(&a.iter().collect::<String>(), ALIGN_ALPHABET_STRICT);
        let eb = encode(&b.iter().collect::<String>(), ALIGN_ALPHABET_STRICT);
        local_global_align(&ea, &eb, score_matrix_strict(), GAP_OPEN, GAP_EXTEND)
    } else {
        let ua: Vec<u32> = a.iter().map(|c| *c as u32).collect();
        let ub: Vec<u32> = b.iter().map(|c| *c as u32).collect();
        local_global_align_unicode(&ua, &ub, GAP_OPEN, GAP_EXTEND)
    }
}

fn align_top_k(a: &[char], b: &[char], k: usize) -> Vec<Alignment> {
    let a_ascii = a.iter().all(|c| c.is_ascii());
    let b_ascii = b.iter().all(|c| c.is_ascii());
    if a_ascii && b_ascii {
        let ea = encode(&a.iter().collect::<String>(), ALIGN_ALPHABET_STRICT);
        let eb = encode(&b.iter().collect::<String>(), ALIGN_ALPHABET_STRICT);
        top_k_ungapped_local_align(&ea, &eb, score_matrix_strict(), k, false, false)
    } else {
        let ua: Vec<u32> = a.iter().map(|c| *c as u32).collect();
        let ub: Vec<u32> = b.iter().map(|c| *c as u32).collect();
        top_k_ungapped_local_align_unicode(&ua, &ub, k, false, false)
    }
}

struct Hsp {
    frag_idx: usize,
    alignment: Alignment,
}

struct AssignedRange {
    fragment: AnchorFragment,
    start: usize,
    end: usize,
}

struct FragmentCandidates {
    fragment: DocumentFragment,
    candidates: Vec<AnchorFragment>,
}

struct IterationResult {
    new_spans: Vec<DocumentFragment>,
    assigned: Vec<AssignedRange>,
}

// ---------------------------------------------------------------------
// Fragment construction / slicing
// ---------------------------------------------------------------------

fn make_document_fragment(
    markdown: &str,
    order_start: i32,
    order_end: i32,
    s: usize,
    e: usize,
) -> DocumentFragment {
    let text = if s == 0 && e == markdown.len() {
        markdown
    } else {
        &markdown[s..e]
    };
    let nt = trim(&strict(text));
    let mut map = nt.source_map;
    if s != 0 {
        for v in &mut map {
            *v += s;
        }
    }
    DocumentFragment {
        normalized: nt.chars,
        normalized_to_source: map,
        order_start,
        order_end,
    }
}

fn make_document_fragments(
    markdown: &str,
    order_start: i32,
    order_end: i32,
) -> Vec<DocumentFragment> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for m in page_marker().find_iter(markdown) {
        let f = make_document_fragment(markdown, order_start, order_end, start, m.start());
        if f.len() > 0 {
            out.push(f);
        }
        start = m.end();
    }
    if start < markdown.len() {
        let f = make_document_fragment(markdown, order_start, order_end, start, markdown.len());
        if f.len() > 0 {
            out.push(f);
        }
    }
    out
}

fn slice_document_fragment(
    span: &DocumentFragment,
    start: usize,
    end: usize,
    order_start: i32,
    order_end: i32,
) -> DocumentFragment {
    if start >= end {
        return DocumentFragment {
            normalized: Vec::new(),
            normalized_to_source: vec![0],
            order_start,
            order_end,
        };
    }
    DocumentFragment {
        normalized: span.normalized[start..end].to_vec(),
        normalized_to_source: span.normalized_to_source[start..end + 1].to_vec(),
        order_start,
        order_end,
    }
}

// ---------------------------------------------------------------------
// Candidate computation / high-confidence selection
// ---------------------------------------------------------------------

fn compute_candidate_alignments(
    fragments: &[DocumentFragment],
    anchor_spans: &[AnchorFragment],
    with_ungapped: bool,
) -> HashMap<AnchorFragment, Vec<Hsp>> {
    let mut hsps: HashMap<AnchorFragment, Vec<Hsp>> = HashMap::new();
    for (i, frag) in fragments.iter().enumerate() {
        let mut compatible = Vec::new();
        for a in anchor_spans {
            let order = a.unit.source_index;
            if order < 0 || (order >= frag.order_start && order < frag.order_end) {
                compatible.push(a);
            }
        }
        if compatible.is_empty() {
            continue;
        }
        if with_ungapped {
            for a in &compatible {
                let alns = align_top_k(&frag.normalized, &a.normalized, 2);
                hsps.entry((*a).clone()).or_default().extend(
                    alns.into_iter().map(|aln| Hsp { frag_idx: i, alignment: aln }),
                );
            }
        } else {
            for a in &compatible {
                let aln = align_local_global(&frag.normalized, &a.normalized);
                hsps.entry((*a).clone())
                    .or_default()
                    .push(Hsp { frag_idx: i, alignment: aln });
            }
        }
    }
    hsps
}

fn assign_high_confidence_spans(
    fragments: &[DocumentFragment],
    anchor_spans: &[AnchorFragment],
    uniqueness_threshold: f64,
    min_overlap: f64,
    with_ungapped: bool,
) -> Vec<FragmentCandidates> {
    let hsps = compute_candidate_alignments(fragments, anchor_spans, with_ungapped);
    let mut assignments: HashMap<usize, Vec<(AnchorFragment, Alignment)>> = HashMap::new();

    for a in anchor_spans {
        let Some(list) = hsps.get(a) else { continue };
        if list.is_empty() {
            continue;
        }
        let mut sorted = list.iter().collect::<Vec<_>>();
        sorted.sort_by(|x, y| y.alignment.score.cmp(&x.alignment.score));
        let best = sorted[0];
        if sorted.len() > 1
            && sorted[1].alignment.score as f64 >= best.alignment.score as f64 * uniqueness_threshold
        {
            continue;
        }
        if best.alignment.stats.len() as f64 >= min_overlap * a.len() as f64 {
            assignments
                .entry(best.frag_idx)
                .or_default()
                .push((a.clone(), best.alignment.clone()));
        }
    }

    let mut result = Vec::new();
    let mut keys: Vec<usize> = assignments.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let mut list = assignments.remove(&k).unwrap();
        list.sort_by(|x, y| y.1.score.cmp(&x.1.score));
        result.push(FragmentCandidates {
            fragment: fragments[k].clone(),
            candidates: list.into_iter().map(|(a, _)| a).collect(),
        });
    }
    result
}

// ---------------------------------------------------------------------
// Span assignment
// ---------------------------------------------------------------------

fn in_range(val: i32, start: i32, end: i32) -> bool {
    start <= val && val < end
}

fn order_consistent(r: &Span, order: i32, order_spans: &HashMap<i32, Vec<Span>>) -> bool {
    let mut lower = r.start;
    let mut upper = r.end;
    for (o, spans) in order_spans {
        if *o < order {
            for s in spans {
                lower = lower.max(s.end);
            }
        } else if *o > order {
            for s in spans {
                upper = upper.min(s.start);
            }
        }
    }
    r.start >= lower && r.end <= upper
}

fn order_range_for_range(
    order_start: i32,
    order_end: i32,
    span_range: &Span,
    order_spans: &HashMap<i32, Span>,
) -> (i32, i32) {
    let mut start = order_start;
    let mut end = order_end;
    for (o, s) in order_spans {
        if s.start <= span_range.start {
            start = start.max(*o);
        }
        if s.end >= span_range.end {
            end = end.min(*o + 1);
        }
    }
    (start, end)
}

struct AssignResult {
    assignments: Vec<AssignedRange>,
    new_spans: Vec<DocumentFragment>,
}

fn assign_spans(fragment: &DocumentFragment, candidates: &[AnchorFragment]) -> AssignResult {
    let filtered: Vec<&AnchorFragment> = candidates
        .iter()
        .filter(|c| {
            let order = c.unit.source_index;
            order < 0 || in_range(order, fragment.order_start, fragment.order_end)
        })
        .collect();

    let mut pairs: Vec<(&AnchorFragment, Alignment)> = filtered
        .iter()
        .map(|c| {
            let aln = align_local_global(&fragment.normalized, &c.normalized);
            (*c, aln)
        })
        .collect();
    pairs.sort_by(|x, y| y.1.score.cmp(&x.1.score));

    let mut assignments = Vec::new();
    let mut covered: Vec<Span> = Vec::new();
    let mut order_spans: HashMap<i32, Vec<Span>> = HashMap::new();

    for (candidate, alignment) in &pairs {
        if (alignment.stats.num_exact_matches as f64) < candidate.len() as f64 * MATCH_FRACTION {
            continue;
        }
        let r = Span::new(alignment.a_start() as usize, alignment.a_end() as usize);
        let order = candidate.unit.source_index;
        if order >= 0 && !order_consistent(&r, order, &order_spans) {
            continue;
        }
        let r_uncovered = crate::range_ops::subtract(&[r], &covered);
        let uncovered_chars: usize = r_uncovered.iter().map(|s| s.len()).sum();
        if (uncovered_chars as f64) < candidate.len() as f64 * NEW_COVERAGE_FRACTION {
            continue;
        }
        if order >= 0 {
            order_spans.entry(order).or_default().extend(r_uncovered.clone());
        }
        covered = crate::range_ops::union(&covered, &r_uncovered);

        let doc_start = fragment.normalized_to_source[r_uncovered[0].start];
        let doc_end = fragment.normalized_to_source[r_uncovered[r_uncovered.len() - 1].end];
        assignments.push(AssignedRange {
            fragment: (*candidate).clone(),
            start: doc_start,
            end: doc_end,
        });
    }

    let mut order_span_bounds: HashMap<i32, Span> = HashMap::new();
    for (o, spans) in &order_spans {
        let min_start = spans.iter().map(|s| s.start).min().unwrap_or(0);
        let max_end = spans.iter().map(|s| s.end).max().unwrap_or(0);
        order_span_bounds.insert(*o, Span::new(min_start, max_end));
    }

    let uncovered = crate::range_ops::subtract(&[Span::new(0, fragment.len())], &covered);
    let mut new_spans = Vec::new();
    for s in &uncovered {
        let (os, oe) = order_range_for_range(fragment.order_start, fragment.order_end, s, &order_span_bounds);
        let nf = slice_document_fragment(fragment, s.start, s.end, os, oe);
        if nf.len() > 0 {
            new_spans.push(nf);
        }
    }
    AssignResult { assignments, new_spans }
}

// ---------------------------------------------------------------------
// Iteration
// ---------------------------------------------------------------------

fn process_iteration(
    iteration_num: usize,
    spans: &[DocumentFragment],
    anchor_spans: &HashSet<AnchorFragment>,
    uniqueness_threshold: f64,
    min_overlap: f64,
) -> IterationResult {
    let mut sorted_anchors: Vec<&AnchorFragment> = anchor_spans.iter().collect();
    sorted_anchors.sort_by(|a, b| {
        a.unit
            .source_index
            .max(0)
            .cmp(&b.unit.source_index.max(0))
            .then(a.unit.text.cmp(&b.unit.text))
    });

    let candidates = assign_high_confidence_spans(
        spans,
        &sorted_anchors.into_iter().cloned().collect::<Vec<_>>(),
        uniqueness_threshold,
        min_overlap,
        iteration_num == 1,
    );

    if candidates.is_empty() {
        return IterationResult {
            new_spans: spans.to_vec(),
            assigned: Vec::new(),
        };
    }

    let mut new_spans = Vec::new();
    let mut all_assigned = Vec::new();
    let mut matched_spans: HashSet<*const DocumentFragment> = HashSet::new();

    for fc in &candidates {
        matched_spans.insert(&fc.fragment as *const DocumentFragment);
        let res = assign_spans(&fc.fragment, &fc.candidates);
        if !res.assignments.is_empty() {
            all_assigned.extend(res.assignments);
        }
        new_spans.extend(res.new_spans);
    }

    for s in spans {
        if !matched_spans.contains(&(s as *const DocumentFragment)) {
            new_spans.push(s.clone());
        }
    }
    IterationResult { new_spans, assigned: all_assigned }
}

// ---------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------

fn align_core(
    markdown: &str,
    units: &[TextUnit],
    uniqueness_threshold: f64,
    min_overlap: f64,
) -> Vec<AlignedSpan> {
    let mut anchor_spans: HashSet<AnchorFragment> = HashSet::new();
    for u in units {
        let nt = trim(&strict(&u.text));
        if !nt.is_empty() {
            anchor_spans.insert(AnchorFragment {
                unit: u.clone(),
                normalized: nt.chars,
            });
        }
    }
    if anchor_spans.is_empty() {
        return Vec::new();
    }

    let max_order = units.iter().map(|u| u.source_index).max().unwrap_or(0);
    let mut spans = make_document_fragments(markdown, 0, max_order + 1);

    let mut all_assigned: Vec<AssignedRange> = Vec::new();
    let mut iteration = 0;
    loop {
        iteration += 1;
        let r = process_iteration(iteration, &spans, &anchor_spans, uniqueness_threshold, min_overlap);
        let assigned_this_iter = !r.assigned.is_empty();
        spans = r.new_spans;
        if assigned_this_iter {
            let assigned_set: HashSet<AnchorFragment> =
                r.assigned.iter().map(|a| a.fragment.clone()).collect();
            anchor_spans.retain(|a| !assigned_set.contains(a));
            all_assigned.extend(r.assigned);
        }
        if anchor_spans.is_empty() || (iteration > 1 && !assigned_this_iter) {
            break;
        }
    }

    let mut result: Vec<AlignedSpan> = all_assigned
        .into_iter()
        .map(|a| AlignedSpan {
            unit: a.fragment.unit,
            start: a.start,
            end: a.end,
            score: 0,
            coverage: 0.0,
        })
        .collect();
    result.sort_by(|a, b| {
        a.unit
            .source_index
            .cmp(&b.unit.source_index)
            .then(a.start.cmp(&b.start))
    });
    result
}

// The last two helpers track whether the most recent iteration produced assignments,
// mirroring anchorite's `if not anchor_spans or (iteration > 1 and not assigned_ranges): break`.

fn anchor_to_text_unit(a: &Anchor) -> TextUnit {
    TextUnit::new(a.text.clone(), a.boxes[0].clone(), a.page)
}

/// Align anchors to a Markdown string (anchorite's `align`).
pub fn align_anchors(
    markdown: &str,
    anchors: &[Anchor],
    uniqueness_threshold: f64,
    min_overlap: f64,
) -> HashMap<Anchor, Span> {
    let mut unit_to_anchor: HashMap<TextUnit, Anchor> = HashMap::new();
    let mut units = Vec::new();
    for a in anchors {
        let u = anchor_to_text_unit(a);
        units.push(u.clone());
        unit_to_anchor.entry(u).or_insert_with(|| a.clone());
    }
    let spans = align_core(markdown, &units, uniqueness_threshold, min_overlap);
    let mut result = HashMap::new();
    for s in spans {
        if let Some(anchor) = unit_to_anchor.get(&s.unit) {
            result.insert(anchor.clone(), Span::new(s.start, s.end));
        }
    }
    result
}

/// Generalized entry point: source units -> aligned spans.
pub fn align(
    markdown: &str,
    units: &[TextUnit],
    uniqueness_threshold: f64,
    min_overlap: f64,
) -> Vec<AlignedSpan> {
    align_core(markdown, units, uniqueness_threshold, min_overlap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Location;

    fn bbox(top: i32, left: i32, bottom: i32, right: i32) -> Location {
        Location::BBox { top, left, bottom, right }
    }

    fn anchor(text: &str, page: i32, loc: Location) -> Anchor {
        Anchor { text: text.to_string(), page, boxes: vec![loc] }
    }

    #[test]
    fn simple_align() {
        let a1 = anchor("hello world", 0, bbox(10, 10, 20, 200));
        let a2 = anchor("goodbye", 0, bbox(30, 10, 40, 200));
        let aln = align_anchors("Hello world. Goodbye.", &[a1.clone(), a2.clone()], 0.5, 0.9);
        assert_eq!(aln.get(&a1).map(|s| (s.start, s.end)), Some((0, 11)));
        assert_eq!(aln.get(&a2).map(|s| (s.start, s.end)), Some((13, 20)));
    }

    #[test]
    fn page_fragmentation() {
        let a0 = anchor("hello", 0, bbox(10, 10, 20, 60));
        let a1 = anchor("world", 1, bbox(10, 10, 20, 60));
        let aln = align_anchors("Hello <!--page--> World", &[a0.clone(), a1.clone()], 0.5, 0.9);
        assert_eq!(aln.get(&a0).map(|s| (s.start, s.end)), Some((0, 5)));
        assert_eq!(aln.get(&a1).map(|s| (s.start, s.end)), Some((18, 23)));
    }

    #[test]
    fn gapped_alignment_skips_inserted() {
        let a = anchor("the spiral nebula was observed", 0, bbox(10, 10, 20, 300));
        let aln = align_anchors(
            "The spiral nebula M31 was observed carefully.",
            &[a.clone()],
            0.5,
            0.9,
        );
        assert_eq!(aln.get(&a).map(|s| (s.start, s.end)), Some((0, 34)));
    }

    #[test]
    fn duplicate_anchors_deduplicated() {
        let a = anchor("hello world", 0, bbox(1, 1, 2, 2));
        let aln = align_anchors("Hello world", &[a.clone(), a.clone()], 0.5, 0.9);
        assert_eq!(aln.len(), 1);
    }

    #[test]
    fn unicode_align_cjk() {
        let a = anchor("你好世界", 0, bbox(10, 10, 20, 60));
        let aln = align_anchors("你好世界", &[a.clone()], 0.5, 0.9);
        assert_eq!(aln.get(&a).map(|s| (s.start, s.end)), Some((0, 12)));
    }
}
