//! Coordinate-span injection (`annotate`) and removal (`strip`), plus Location
//! encode/parse — the Rust port of anchorite's `annotate`/`strip`.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

use crate::model::{AlignedSpan, Anchor, Location, Span, StrippedMarkdown, ValidationSpan};

static MATH: OnceLock<Regex> = OnceLock::new();
fn math_re() -> &'static Regex {
    MATH.get_or_init(|| Regex::new(r"(?s)(\$\$.*?\$\$|\$[^$]+?\$)").unwrap())
}

static TOKEN: OnceLock<Regex> = OnceLock::new();
fn token_re() -> &'static Regex {
    TOKEN.get_or_init(|| {
        Regex::new(
            r#"(?P<start><span data-(?:location="(?P<loc>[^"]*)"|bbox="(?P<bbox>[^"]*)"\s+data-page="(?P<page>\d+)")>)|(?P<end></span>)"#,
        )
        .unwrap()
    })
}

// ---------------------------------------------------------------------
// Location encode / parse
// ---------------------------------------------------------------------

pub fn encode_location(loc: &Location) -> String {
    match loc {
        Location::Time { start_ms, end_ms } => format!("time:{start_ms},{end_ms}"),
        Location::BBox { top, left, bottom, right } => {
            format!("bbox:{top},{left},{bottom},{right}")
        }
        Location::Cell { sheet, row, col, end_row, end_col } => {
            format!("cell:{sheet}:{row}:{col}:{end_row}:{end_col}")
        }
        Location::Selector(s) => format!("selector:{s}"),
        Location::Offset { start, end } => format!("offset:{start},{end}"),
    }
}

pub fn parse_location(s: &str) -> Location {
    let colon = s.find(':').expect("invalid data-location");
    let (kind, value) = (&s[..colon], &s[colon + 1..]);
    match kind {
        "time" => {
            let p: Vec<&str> = value.split(',').collect();
            Location::Time {
                start_ms: p[0].parse().unwrap(),
                end_ms: p[1].parse().unwrap(),
            }
        }
        "bbox" => {
            let p: Vec<&str> = value.split(',').collect();
            Location::BBox {
                top: p[0].parse().unwrap(),
                left: p[1].parse().unwrap(),
                bottom: p[2].parse().unwrap(),
                right: p[3].parse().unwrap(),
            }
        }
        "cell" => {
            let p: Vec<&str> = value.split(':').collect();
            Location::Cell {
                sheet: p[0].to_string(),
                row: p[1].parse().unwrap(),
                col: p[2].parse().unwrap(),
                end_row: p[3].parse().unwrap(),
                end_col: p[4].parse().unwrap(),
            }
        }
        "selector" => Location::Selector(value.to_string()),
        "offset" => {
            let p: Vec<&str> = value.split(',').collect();
            Location::Offset {
                start: p[0].parse().unwrap(),
                end: p[1].parse().unwrap(),
            }
        }
        other => panic!("unknown location kind: {other}"),
    }
}

// ---------------------------------------------------------------------
// annotate
// ---------------------------------------------------------------------

struct TagSpan {
    start: usize,
    end: usize,
    location_str: String,
    page: i32,
    index: usize,
}

struct Insertion {
    position: usize,
    is_closing: bool,
    length: usize,
    index: usize,
    tag: String,
}

fn annotate_core(text: &str, spans: &[TagSpan], bbox_mode: bool) -> String {
    let mut math_ranges = Vec::new();
    for m in math_re().find_iter(text) {
        math_ranges.push(Span::new(m.start(), m.end()));
    }

    let mut insertions = Vec::new();
    for s in spans {
        if s.start == s.end {
            continue;
        }
        let mut start = s.start;
        let mut end = s.end;
        for mr in &math_ranges {
            if start.max(mr.start) < end.min(mr.end) {
                start = start.min(mr.start);
                end = end.max(mr.end);
                break;
            }
        }
        let start_tag = if bbox_mode {
            format!(
                "<span data-bbox=\"{}\" data-page=\"{}\">",
                s.location_str, s.page
            )
        } else {
            format!("<span data-location=\"{}\">", s.location_str)
        };
        insertions.push(Insertion {
            position: start,
            is_closing: false,
            length: end - start,
            index: s.index,
            tag: start_tag,
        });
        insertions.push(Insertion {
            position: end,
            is_closing: true,
            length: end - start,
            index: s.index,
            tag: "</span>".to_string(),
        });
    }

    // Sort into final left-to-right output order: ascending position, and for
    // tags sharing a position the reverse of the old reverse-insertion order.
    insertions.sort_by(|x, y| cmp_insertion(y, x));

    // Single linear pass instead of one `insert_str` per tag (which was O(n²)).
    let extra: usize = insertions.iter().map(|i| i.tag.len()).sum();
    let mut result = String::with_capacity(text.len() + extra);
    let mut cursor = 0usize;
    for ins in &insertions {
        result.push_str(&text[cursor..ins.position]);
        result.push_str(&ins.tag);
        cursor = ins.position;
    }
    result.push_str(&text[cursor..]);
    result
}

/// Order in which insertions were applied by the old reverse-position loop.
/// Reversing it yields the final left-to-right order at a shared position.
fn cmp_insertion(x: &Insertion, y: &Insertion) -> std::cmp::Ordering {
    y.position
        .cmp(&x.position)
        .then_with(|| x.is_closing.cmp(&y.is_closing))
        .then_with(|| {
            if x.is_closing {
                y.length.cmp(&x.length)
            } else {
                x.length.cmp(&y.length)
            }
        })
        .then_with(|| {
            if x.is_closing {
                x.index.cmp(&y.index)
            } else {
                y.index.cmp(&x.index)
            }
        })
}

/// anchorite-compatible entry point: `HashMap<Anchor, Span>` -> data-bbox/data-page.
pub fn annotate_anchors(markdown: &str, alignment: &HashMap<Anchor, Span>) -> String {
    let mut spans = Vec::new();
    for (i, (a, s)) in alignment.iter().enumerate() {
        let mut box_str = String::new();
        for b in &a.boxes {
            if let Location::BBox { top, left, bottom, right } = b {
                if !box_str.is_empty() {
                    box_str.push(';');
                }
                box_str.push_str(&format!("{top},{left},{bottom},{right}"));
            }
        }
        spans.push(TagSpan {
            start: s.start,
            end: s.end,
            location_str: box_str,
            page: a.page,
            index: i,
        });
    }
    annotate_core(markdown, &spans, true)
}

/// Generalized entry point: data-location.
pub fn annotate(markdown: &str, spans: &[AlignedSpan]) -> String {
    let mut tags = Vec::new();
    for (i, s) in spans.iter().enumerate() {
        tags.push(TagSpan {
            start: s.start,
            end: s.end,
            location_str: encode_location(&s.unit.location),
            page: s.unit.source_index,
            index: i,
        });
    }
    annotate_core(markdown, &tags, false)
}

// ---------------------------------------------------------------------
// strip
// ---------------------------------------------------------------------

/// Remove `<span>` annotation tags and build a validation map.
pub fn strip(annotated: &str) -> StrippedMarkdown {
    let mut plain = String::new();
    let mut validation_map = Vec::new();
    let mut stack: Vec<(usize, Location)> = Vec::new();

    let mut last_pos = 0usize;
    let mut plain_pos = 0usize;

    for caps in token_re().captures_iter(annotated) {
        let whole = caps.get(0).unwrap();
        plain.push_str(&annotated[last_pos..whole.start()]);
        plain_pos += whole.start() - last_pos;

        if caps.name("start").is_some() {
            let loc = if let Some(l) = caps.name("loc") {
                parse_location(l.as_str())
            } else {
                let bbox = caps.name("bbox").unwrap().as_str();
                let p: Vec<&str> = bbox.split(',').collect();
                Location::BBox {
                    top: p[0].parse().unwrap(),
                    left: p[1].parse().unwrap(),
                    bottom: p[2].parse().unwrap(),
                    right: p[3].parse().unwrap(),
                }
            };
            stack.push((plain_pos, loc));
        } else if let Some((start_pos, loc)) = stack.pop() {
            validation_map.push(ValidationSpan {
                start: start_pos,
                end: plain_pos,
                location: loc,
            });
        }
        last_pos = whole.end();
    }
    plain.push_str(&annotated[last_pos..]);

    validation_map.sort_by_key(|v| v.start);
    StrippedMarkdown {
        plain_text: plain,
        validation_map,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Location;

    fn bbox(top: i32, left: i32, bottom: i32, right: i32) -> Location {
        Location::BBox { top, left, bottom, right }
    }

    #[test]
    fn encode_parse_roundtrip() {
        let cases = vec![
            Location::Time { start_ms: 1000, end_ms: 2500 },
            bbox(52, 120, 68, 880),
            Location::Cell { sheet: "S".into(), row: 0, col: 1, end_row: 2, end_col: 3 },
            Location::Selector("p:nth-child(2)".into()),
            Location::Offset { start: 0, end: 5 },
        ];
        for loc in cases {
            assert_eq!(parse_location(&encode_location(&loc)), loc);
        }
    }

    #[test]
    fn annotate_nested_spans() {
        let a_outer = Anchor {
            text: "hello world".into(),
            page: 0,
            boxes: vec![bbox(10, 10, 20, 200)],
        };
        let a_inner = Anchor {
            text: "world".into(),
            page: 0,
            boxes: vec![bbox(15, 60, 25, 100)],
        };
        let mut aln = HashMap::new();
        aln.insert(a_outer, Span::new(0, 11));
        aln.insert(a_inner, Span::new(6, 11));
        let out = annotate_anchors("Hello world", &aln);
        assert!(out.contains("<span data-bbox=\"10,10,20,200\" data-page=\"0\">Hello "));
        assert!(out.contains("<span data-bbox=\"15,60,25,100\" data-page=\"0\">world</span></span>"));
    }

    #[test]
    fn annotate_math_snapping() {
        let a = Anchor {
            text: "start x".into(),
            page: 0,
            boxes: vec![bbox(10, 10, 20, 100)],
        };
        let mut aln = HashMap::new();
        aln.insert(a, Span::new(0, 7));
        let out = annotate_anchors("start $x^2$ end", &aln);
        assert_eq!(
            out,
            "<span data-bbox=\"10,10,20,100\" data-page=\"0\">start $x^2$</span> end"
        );
    }

    #[test]
    fn strip_roundtrip() {
        let annotated =
            "<span data-location=\"time:0,5\">hello</span> world";
        let stripped = strip(annotated);
        assert_eq!(stripped.plain_text, "hello world");
        assert_eq!(stripped.validation_map.len(), 1);
        assert_eq!(
            stripped.validation_map[0].location,
            Location::Time { start_ms: 0, end_ms: 5 }
        );
    }

    #[test]
    fn strip_no_tags_is_identity() {
        let stripped = strip("plain, no tags");
        assert_eq!(stripped.plain_text, "plain, no tags");
        assert!(stripped.validation_map.is_empty());
    }
}
