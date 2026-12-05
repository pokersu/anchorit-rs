//! C ABI export layer for calling the alignment core from Java (FFM/JNI).

use std::ffi::{c_char, CStr, CString};

use serde::{Deserialize, Serialize};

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
// ancorit_locate: given generic units (same shape as ancorit_annotate) and
// a context, return the matching units' locations as a JSON array.
// ---------------------------------------------------------------------

#[derive(Serialize)]
struct LocatedUnit {
    kind: String,
    source_index: i32,
    score: i32,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    top: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    left: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bottom: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    right: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sheet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    col: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_row: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_col: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selector: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset_start: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset_end: Option<usize>,
}

fn to_located(location: &Location, source_index: i32, score: i32, text: &str) -> LocatedUnit {
    let mut u = LocatedUnit {
        kind: location.kind().to_string(),
        source_index,
        score,
        text: text.to_string(),
        start_ms: None,
        end_ms: None,
        top: None,
        left: None,
        bottom: None,
        right: None,
        sheet: None,
        row: None,
        col: None,
        end_row: None,
        end_col: None,
        selector: None,
        offset_start: None,
        offset_end: None,
    };
    match location {
        Location::Time { start_ms, end_ms } => {
            u.start_ms = Some(*start_ms);
            u.end_ms = Some(*end_ms);
        }
        Location::BBox { top, left, bottom, right } => {
            u.top = Some(*top);
            u.left = Some(*left);
            u.bottom = Some(*bottom);
            u.right = Some(*right);
        }
        Location::Cell { sheet, row, col, end_row, end_col } => {
            u.sheet = Some(sheet.clone());
            u.row = Some(*row);
            u.col = Some(*col);
            u.end_row = Some(*end_row);
            u.end_col = Some(*end_col);
        }
        Location::Selector(s) => u.selector = Some(s.clone()),
        Location::Offset { start, end } => {
            u.offset_start = Some(*start);
            u.offset_end = Some(*end);
        }
    }
    u
}

fn normalize_cps(text: &str) -> Vec<u32> {
    let nt = strict(text);
    trim(&nt).chars.iter().map(|&c| c as u32).collect()
}

/// Locate `context` against generic units and return matching locations.
///
/// `units_json` shape (same as `ancorit_annotate`):
/// `[{"text","kind","source_index", ...kind-specific fields}]`. The OCR/backend
/// adapter lives in the caller; the FFI layer is backend-agnostic.
///
/// Returns a JSON array of matches (full matches first, best-first), each
/// `{"kind","source_index","score","text", ...kind-specific location fields}`;
/// a null pointer on bad input. Caller frees with `ancorit_free`.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate(units_json_ptr: *const c_char, context_ptr: *const c_char) -> *mut c_char {
    if units_json_ptr.is_null() || context_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let units_json = unsafe { CStr::from_ptr(units_json_ptr) }.to_string_lossy().to_string();
    let context = unsafe { CStr::from_ptr(context_ptr) }.to_string_lossy().to_string();

    let ffi_units: Vec<FfiUnit> = match serde_json::from_str(&units_json) {
        Ok(u) => u,
        Err(_) => return std::ptr::null_mut(),
    };
    let units: Vec<TextUnit> = ffi_units
        .iter()
        .map(|u| TextUnit::new(u.text.clone(), to_location(u), u.source_index))
        .collect();

    let q = normalize_cps(&context);
    if units.is_empty() || q.is_empty() {
        return std::ptr::null_mut();
    }

    let mut matches: Vec<LocatedUnit> = Vec::new();
    for unit in &units {
        let t = normalize_cps(&unit.text);
        if t.is_empty() {
            continue;
        }
        let score = local_align_unicode(&t, &q, -2, -2).score;
        if score <= 0 {
            continue;
        }
        matches.push(to_located(&unit.location, unit.source_index, score, &unit.text));
    }
    matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.source_index.cmp(&b.source_index)));

    // Full matches (score >= context length) first; otherwise the single best.
    let full: Vec<&LocatedUnit> = matches.iter().filter(|m| m.score as usize >= q.len()).collect();
    let result: Vec<&LocatedUnit> = if full.is_empty() {
        matches.iter().take(1).collect()
    } else {
        full
    };

    match serde_json::to_string(&result) {
        Ok(s) => CString::new(s).map(|c| c.into_raw()).unwrap_or(std::ptr::null_mut()),
        Err(_) => std::ptr::null_mut(),
    }
}
