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
// ancorit_locate: given generic units (same shape as ancorit_annotate) and a
// context (+ optional value), return the matching units' locations as JSON.
// ---------------------------------------------------------------------

#[derive(Serialize, Clone)]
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
    // value-level bbox estimate (character-proportional; bbox backend only)
    #[serde(skip_serializing_if = "Option::is_none")]
    value_top: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_left: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_bottom: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value_right: Option<i32>,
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
        value_top: None,
        value_left: None,
        value_bottom: None,
        value_right: None,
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

/// Estimate a value's sub-block bbox by character proportion (bbox backend only).
fn estimate_value_bbox(unit: &TextUnit, t: &[u32], v: &[u32]) -> Option<(i32, i32, i32, i32)> {
    let Location::BBox { top, left, bottom, right } = unit.location else {
        return None;
    };
    let aln = local_align_unicode(t, v, -2, -2);
    let total = t.len().max(1) as f64;
    let s = aln.a_start() as f64 / total;
    let e = aln.a_end() as f64 / total;
    let width = (right - left) as f64;
    let vl = left as f64 + s * width;
    let vr = left as f64 + e * width;
    Some((top, vl.round() as i32, bottom, vr.round() as i32))
}

/// Locate one {context, value} against the units, returning matches (best first).
fn locate_one(units: &[TextUnit], context: &str, value: &str) -> Vec<LocatedUnit> {
    let q = normalize_cps(context);
    let v = normalize_cps(value);

    let mut matches: Vec<LocatedUnit> = Vec::new();
    for unit in units {
        let t = normalize_cps(&unit.text);
        if t.is_empty() {
            continue;
        }

        // The context must fully match this unit (disambiguation for repeats).
        let ctx_ok = q.is_empty() || local_align_unicode(&t, &q, -2, -2).score as usize >= q.len();
        if !ctx_ok {
            continue;
        }

        let (score, value_bbox) = if v.is_empty() {
            (local_align_unicode(&t, &q, -2, -2).score, None)
        } else {
            let aln = local_align_unicode(&t, &v, -2, -2);
            (aln.score, estimate_value_bbox(unit, &t, &v))
        };
        if score <= 0 {
            continue;
        }

        let mut lu = to_located(&unit.location, unit.source_index, score, &unit.text);
        if let Some((vt, vl, vb, vr)) = value_bbox {
            lu.value_top = Some(vt);
            lu.value_left = Some(vl);
            lu.value_bottom = Some(vb);
            lu.value_right = Some(vr);
        }
        matches.push(lu);
    }

    matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.source_index.cmp(&b.source_index)));

    // Full matches (score >= query length) first; otherwise the single best.
    let query_len = if v.is_empty() { q.len() } else { v.len() };
    let full: Vec<LocatedUnit> = matches
        .iter()
        .filter(|m| m.score as usize >= query_len)
        .cloned()
        .collect();
    if full.is_empty() {
        matches.into_iter().take(1).collect()
    } else {
        full
    }
}

/// Locate `context` (optionally with a `value` for sub-block precision) against
/// generic units and return matching locations.
///
/// `units_json` shape (same as `ancorit_annotate`):
/// `[{"text","kind","source_index", ...kind-specific fields}]`.
/// `value` may be empty; when non-empty, bbox results additionally carry
/// `value_top/value_left/value_bottom/value_right` (character-proportional estimate).
///
/// Returns a JSON array of matches, or a null pointer on bad input.
/// Caller frees with `ancorit_free`.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate(
    units_json_ptr: *const c_char,
    context_ptr: *const c_char,
    value_ptr: *const c_char,
) -> *mut c_char {
    if units_json_ptr.is_null() || context_ptr.is_null() || value_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let units_json = unsafe { CStr::from_ptr(units_json_ptr) }.to_string_lossy().to_string();
    let context = unsafe { CStr::from_ptr(context_ptr) }.to_string_lossy().to_string();
    let value = unsafe { CStr::from_ptr(value_ptr) }.to_string_lossy().to_string();

    let ffi_units: Vec<FfiUnit> = match serde_json::from_str(&units_json) {
        Ok(u) => u,
        Err(_) => return std::ptr::null_mut(),
    };
    let units: Vec<TextUnit> = ffi_units
        .iter()
        .map(|u| TextUnit::new(u.text.clone(), to_location(u), u.source_index))
        .collect();
    if units.is_empty() {
        return std::ptr::null_mut();
    }

    let matches = locate_one(&units, &context, &value);
    serde_json::to_string(&matches)
        .ok()
        .and_then(|s| CString::new(s).ok())
        .map(|c| c.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Batch locate: `[{"context","value"}]` against generic units.
///
/// `queries_json` shape: `[{"context":"...","value":"..."}]` (`value` optional).
/// Returns `[{"context","value","matches":[...]}]`, or a null pointer on bad input.
#[derive(Deserialize)]
struct LocateQuery {
    context: String,
    #[serde(default)]
    value: String,
}

#[derive(Serialize)]
struct LocateQueryResult {
    context: String,
    value: String,
    matches: Vec<LocatedUnit>,
}

#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate_many(
    units_json_ptr: *const c_char,
    queries_json_ptr: *const c_char,
) -> *mut c_char {
    if units_json_ptr.is_null() || queries_json_ptr.is_null() {
        return std::ptr::null_mut();
    }
    let units_json = unsafe { CStr::from_ptr(units_json_ptr) }.to_string_lossy().to_string();
    let queries_json = unsafe { CStr::from_ptr(queries_json_ptr) }.to_string_lossy().to_string();

    let ffi_units: Vec<FfiUnit> = match serde_json::from_str(&units_json) {
        Ok(u) => u,
        Err(_) => return std::ptr::null_mut(),
    };
    let units: Vec<TextUnit> = ffi_units
        .iter()
        .map(|u| TextUnit::new(u.text.clone(), to_location(u), u.source_index))
        .collect();
    let queries: Vec<LocateQuery> = match serde_json::from_str(&queries_json) {
        Ok(q) => q,
        Err(_) => return std::ptr::null_mut(),
    };

    let results: Vec<LocateQueryResult> = queries
        .iter()
        .map(|q| LocateQueryResult {
            context: q.context.clone(),
            value: q.value.clone(),
            matches: locate_one(&units, &q.context, &q.value),
        })
        .collect();

    serde_json::to_string(&results)
        .ok()
        .and_then(|s| CString::new(s).ok())
        .map(|c| c.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
