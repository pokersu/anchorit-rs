//! Visual/spatial backend: OCR JSON with bounding boxes (PDF/TIFF/image).

use serde_json::Value;

use crate::model::{Location, TextUnit};

/// Build a `Location::BBox` from a 4-element coordinate tuple.
pub fn make_bbox(coords: &[f64], layout: &str, scale: f64) -> Location {
    assert_eq!(coords.len(), 4, "expected 4 coordinates");
    let a = coords[0] * scale;
    let b = coords[1] * scale;
    let c = coords[2] * scale;
    let d = coords[3] * scale;
    let (top, left, bottom, right) = match layout {
        "tlbr" => (a, b, c, d),
        "ltrb" => (b, a, d, c),
        "ltwh" => (b, a, b + d, a + c),
        other => panic!("unknown layout {other}; use tlbr, ltrb, or ltwh"),
    };
    Location::BBox {
        top: top.round() as i32,
        left: left.round() as i32,
        bottom: bottom.round() as i32,
        right: right.round() as i32,
    }
}

/// Generic rect list: `[{"text","page","rect":[t,l,b,r]}]` (0-1000 by default).
pub fn from_rects(json: &str) -> Result<Vec<TextUnit>, serde_json::Error> {
    from_rects_with(json, "tlbr", 1.0)
}

pub fn from_rects_with(json: &str, layout: &str, scale: f64) -> Result<Vec<TextUnit>, serde_json::Error> {
    let root: Value = serde_json::from_str(json)?;
    let mut units = Vec::new();
    if let Some(items) = root.as_array() {
        for item in items {
            let text = item.get("text").and_then(|t| t.as_str()).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let page = item.get("page").and_then(|p| p.as_i64()).unwrap_or(0) as i32;
            let box_node = item.get("rect").or_else(|| item.get("bbox"));
            let coords: Vec<f64> = box_node
                .and_then(|b| b.as_array())
                .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect())
                .unwrap_or_default();
            if coords.len() != 4 {
                continue;
            }
            units.push(TextUnit::new(text, make_bbox(&coords, layout, scale), page));
        }
    }
    Ok(units)
}

fn vertices_to_bbox(vertices: &[Value]) -> Location {
    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::MIN;
    let mut max_y = f64::MIN;
    for v in vertices {
        let x = v.get("x").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let y = v.get("y").and_then(|y| y.as_f64()).unwrap_or(0.0);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Location::BBox {
        top: (min_y * 1000.0).round() as i32,
        left: (min_x * 1000.0).round() as i32,
        bottom: (max_y * 1000.0).round() as i32,
        right: (max_x * 1000.0).round() as i32,
    }
}

/// Google Document AI `document` JSON, extracted at line granularity.
pub fn from_google_document_ai(json: &str) -> Result<Vec<TextUnit>, serde_json::Error> {
    let doc: Value = serde_json::from_str(json)?;
    let full_text = doc.get("text").and_then(|t| t.as_str()).unwrap_or("");
    let mut units = Vec::new();

    if let Some(pages) = doc.get("pages").and_then(|p| p.as_array()) {
        for page in pages {
            let page_no = page.get("pageNumber").and_then(|p| p.as_i64()).unwrap_or(1) as i32 - 1;
            if let Some(blocks) = page.get("blocks").and_then(|b| b.as_array()) {
                for block in blocks {
                    if let Some(paras) = block.get("paragraphs").and_then(|p| p.as_array()) {
                        for para in paras {
                            if let Some(lines) = para.get("lines").and_then(|l| l.as_array()) {
                                for line in lines {
                                    let layout = line.get("layout");
                                    let vertices = layout
                                        .and_then(|l| l.get("boundingPoly"))
                                        .and_then(|b| b.get("normalizedVertices"))
                                        .and_then(|v| v.as_array());
                                    let Some(vertices) = vertices else { continue };
                                    let text = layout
                                        .and_then(|l| l.get("textAnchor"))
                                        .and_then(|t| t.get("textSegments"))
                                        .and_then(|s| s.as_array())
                                        .map(|segs| {
                                            let start = segs.first()
                                                .and_then(|s| s.get("startIndex"))
                                                .and_then(|s| s.as_str())
                                                .and_then(|s| s.parse::<usize>().ok())
                                                .unwrap_or(0);
                                            let end = segs.last()
                                                .and_then(|s| s.get("endIndex"))
                                                .and_then(|s| s.as_str())
                                                .and_then(|s| s.parse::<usize>().ok())
                                                .unwrap_or(start);
                                            full_text.get(start..end).unwrap_or("").to_string()
                                        })
                                        .unwrap_or_else(|| {
                                            line.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string()
                                        });
                                    if !text.is_empty() {
                                        units.push(TextUnit::new(text, vertices_to_bbox(vertices), page_no));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_rects_basic() {
        let units = from_rects(r#"[{"text":"hello","page":0,"rect":[10,20,30,40]}]"#).unwrap();
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].location, Location::BBox { top: 10, left: 20, bottom: 30, right: 40 });
    }

    #[test]
    fn make_bbox_layouts() {
        assert_eq!(make_bbox(&[120.0, 52.0, 760.0, 16.0], "ltwh", 1.0), Location::BBox { top: 52, left: 120, bottom: 68, right: 880 });
        assert_eq!(make_bbox(&[0.052, 0.12, 0.068, 0.88], "tlbr", 1000.0), Location::BBox { top: 52, left: 120, bottom: 68, right: 880 });
    }
}
