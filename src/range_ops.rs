//! Integer interval arithmetic — the Rust port of anchorite's `range_ops.py`.

use crate::model::Span;

fn merge(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort();
    let mut merged: Vec<Span> = Vec::new();
    for s in spans {
        if let Some(last) = merged.last_mut() {
            if last.end >= s.start {
                last.end = last.end.max(s.end);
                continue;
            }
        }
        merged.push(s);
    }
    merged
}

/// Set difference A - B.
pub fn subtract(a: &[Span], b: &[Span]) -> Vec<Span> {
    let b_merged = merge(b.to_vec());
    let mut out = Vec::new();
    for s in a {
        let mut cur = s.start;
        for bspan in &b_merged {
            if bspan.end <= cur {
                continue;
            }
            if bspan.start >= s.end {
                break;
            }
            let bs = bspan.start.max(cur);
            let be = bspan.end.min(s.end);
            if bs > cur {
                out.push(Span::new(cur, bs));
            }
            cur = be;
            if cur >= s.end {
                break;
            }
        }
        if cur < s.end {
            out.push(Span::new(cur, s.end));
        }
    }
    out
}

/// Union A | B (overlapping or adjacent ranges merged).
pub fn union(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut all = a.to_vec();
    all.extend_from_slice(b);
    merge(all)
}

/// Intersection A & B.
pub fn intersect(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    for sa in a {
        for sb in b {
            let s = sa.start.max(sb.start);
            let e = sa.end.min(sb.end);
            if s < e {
                out.push(Span::new(s, e));
            }
        }
    }
    merge(out)
}

pub fn in_range(val: usize, r: &Span) -> bool {
    r.start <= val && val < r.end
}

pub fn overlaps(r1: &Span, r2: &Span) -> bool {
    r1.start < r2.end && r1.end > r2.start
}

pub fn contained(r1: &Span, r2: &Span) -> bool {
    r1.start >= r2.start && r1.end <= r2.end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtract_basic() {
        assert_eq!(
            subtract(&[Span::new(0, 10)], &[Span::new(3, 7)]),
            vec![Span::new(0, 3), Span::new(7, 10)]
        );
    }

    #[test]
    fn union_merges_adjacent() {
        assert_eq!(
            union(&[Span::new(0, 3)], &[Span::new(3, 5)]),
            vec![Span::new(0, 5)]
        );
    }

    #[test]
    fn intersect_basic() {
        assert_eq!(
            intersect(&[Span::new(0, 5)], &[Span::new(3, 8)]),
            vec![Span::new(3, 5)]
        );
    }

    #[test]
    fn half_open_boundaries() {
        assert!(in_range(0, &Span::new(0, 5)));
        assert!(in_range(4, &Span::new(0, 5)));
        assert!(!in_range(5, &Span::new(0, 5)));
        assert!(overlaps(&Span::new(0, 5), &Span::new(4, 8)));
        assert!(!overlaps(&Span::new(0, 5), &Span::new(5, 8)));
    }

    #[test]
    fn contained_basic() {
        assert!(contained(&Span::new(2, 4), &Span::new(0, 10)));
        assert!(!contained(&Span::new(0, 10), &Span::new(2, 4)));
    }
}
