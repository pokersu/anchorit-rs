//! C ABI export layer for calling the alignment core from Java (FFM/JNI).

use std::ffi::{c_char, CStr, CString};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::alignment::local_align_unicode;
use crate::annotate;
use crate::engine;
use crate::model::{Location, TextUnit};
use crate::normalize::{strict, trim};

#[derive(Deserialize)]
struct FfiUnit {
    text: String,
    kind: String,
    #[serde(default)]
    start_ms: i64,
    #[serde(default)]
    end_ms: i64,
    #[serde(default)]
    top: i32,
    #[serde(default)]
    left: i32,
    #[serde(default)]
    bottom: i32,
    #[serde(default)]
    right: i32,
    #[serde(default)]
    sheet: String,
    #[serde(default)]
    row: i32,
    #[serde(default)]
    col: i32,
    #[serde(default)]
    end_row: i32,
    #[serde(default)]
    end_col: i32,
    #[serde(default)]
    selector: String,
    #[serde(default)]
    offset_start: usize,
    #[serde(default)]
    offset_end: usize,
    #[serde(default)]
    source_index: i32,
}

fn to_location(u: &FfiUnit) -> Location {
    match u.kind.as_str() {
        "time" => Location::Time { start_ms: u.start_ms, end_ms: u.end_ms },
        "bbox" => Location::BBox { top: u.top, left: u.left, bottom: u.bottom, right: u.right },
        "cell" => Location::Cell {
            sheet: u.sheet.clone(),
            row: u.row,
            col: u.col,
            end_row: u.end_row,
            end_col: u.end_col,
        },
        "selector" => Location::Selector(u.selector.clone()),
        "offset" => Location::Offset { start: u.offset_start, end: u.offset_end },
        other => panic!("unknown location kind: {other}"),
    }
}

/// Align `units_json` onto `markdown` and return the annotated Markdown as a
/// NUL-terminated C string (caller must free with `ancorit_free`).
///
/// `units_json` shape: `[{"text","kind","source_index", ...kind-specific fields}]`.
/// Returns a null pointer on parse failure.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_annotate(markdown_ptr: *const c_char, units_json_ptr: *const c_char) -> *mut c_char {
    if markdown_ptr.is_null() || units_json_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let markdown = unsafe { CStr::from_ptr(markdown_ptr) }.to_string_lossy().to_string();
    let units_json = unsafe { CStr::from_ptr(units_json_ptr) }.to_string_lossy().to_string();

    let ffi_units: Vec<FfiUnit> = match serde_json::from_str(&units_json) {
        Ok(u) => u,
        Err(_) => return std::ptr::null_mut(),
    };
    let units: Vec<TextUnit> = ffi_units
        .iter()
        .map(|u| TextUnit::new(u.text.clone(), to_location(u), u.source_index))
        .collect();

    let spans = engine::align(&markdown, &units, 0.5, 0.9);
    let annotated = annotate::annotate(&markdown, &spans);
    CString::new(annotated).map(|c| c.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Free a C string returned by `ancorit_annotate`.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_free(s: *mut c_char) {
    if !s.is_null() {
        unsafe { drop(CString::from_raw(s)) };
    }
}

// ---------------------------------------------------------------------
// ancorit_locate: given a PaddleOCR JSON (source data) and a context,
// return the matching block bboxes as a JSON array.
// ---------------------------------------------------------------------

#[derive(Serialize)]
struct LocatedBbox {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
    page: i32,
    score: i32,
    text: String,
}

/// Parse a PaddleOCR result JSON into BBox TextUnits (pixel coordinates).
fn parse_paddleocr_units(json: &str) -> Vec<TextUnit> {
    let v: Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let mut units = Vec::new();
    for doc in v["documents"].as_array().into_iter().flatten() {
        let page = doc["metadata"]["page_number"].as_i64().unwrap_or(1) as i32 - 1;
        for b in doc["metadata"]["blocks"].as_array().into_iter().flatten() {
            let text = b["text"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                continue;
            }
            let bb = &b["bbox"];
            let x = bb["x"].as_f64().unwrap_or(0.0);
            let y = bb["y"].as_f64().unwrap_or(0.0);
            let w = bb["width"].as_f64().unwrap_or(0.0);
            let h = bb["height"].as_f64().unwrap_or(0.0);
            units.push(TextUnit::new(
                text,
                Location::BBox {
                    top: y.round() as i32,
                    left: x.round() as i32,
                    bottom: (y + h).round() as i32,
                    right: (x + w).round() as i32,
                },
                page,
            ));
        }
    }
    units
}

fn normalize_cps(text: &str) -> Vec<u32> {
    let nt = strict(text);
    trim(&nt).chars.iter().map(|&c| c as u32).collect()
}

/// Locate `context` against a PaddleOCR JSON and return matching block bboxes.
///
/// `ocr_json` shape: `{"documents":[{"metadata":{"page_number","blocks":[{"text","bbox":{"x","y","width","height"}}]}}]}`.
/// Returns a JSON array `[{"top","left","bottom","right","page","score","text"}]`
/// (full matches first, best-first); a null pointer on bad input. Caller frees
/// with `ancorit_free`.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate(ocr_json_ptr: *const c_char, context_ptr: *const c_char) -> *mut c_char {
    if ocr_json_ptr.is_null() || context_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let ocr_json = unsafe { CStr::from_ptr(ocr_json_ptr) }.to_string_lossy().to_string();
    let context = unsafe { CStr::from_ptr(context_ptr) }.to_string_lossy().to_string();

    let units = parse_paddleocr_units(&ocr_json);
    let q = normalize_cps(&context);
    if units.is_empty() || q.is_empty() {
        return std::ptr::null_mut();
    }

    let mut matches: Vec<LocatedBbox> = Vec::new();
    for unit in &units {
        let t = normalize_cps(&unit.text);
        if t.is_empty() {
            continue;
        }
        let score = local_align_unicode(&t, &q, -2, -2).score;
        if score <= 0 {
            continue;
        }
        if let Location::BBox { top, left, bottom, right } = unit.location {
            matches.push(LocatedBbox {
                top,
                left,
                bottom,
                right,
                page: unit.source_index,
                score,
                text: unit.text.clone(),
            });
        }
    }
    matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.page.cmp(&b.page)));

    // Full matches (score >= context length) first; otherwise the single best.
    let full: Vec<&LocatedBbox> = matches.iter().filter(|m| m.score as usize >= q.len()).collect();
    let result: Vec<&LocatedBbox> = if full.is_empty() {
        matches.iter().take(1).collect()
    } else {
        full
    };

    match serde_json::to_string(&result) {
        Ok(s) => CString::new(s).map(|c| c.into_raw()).unwrap_or(std::ptr::null_mut()),
        Err(_) => std::ptr::null_mut(),
    }
}
