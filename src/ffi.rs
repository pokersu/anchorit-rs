//! C ABI export layer for calling the alignment core from Java (FFM/JNI).
//!
//! The FFI surface is backend-agnostic: it accepts/returns generic units of the
//! shape `{"text","kind","source_index", ...kind-specific fields}`. OCR-engine
//! adapters live in the caller (e.g. Java's `PaddleOcr`). Locate/alignment logic
//! lives in `crate::locate`; this file only translates between C strings / JSON
//! and Rust types.

use std::ffi::{c_char, CStr, CString};

use serde::{Deserialize, Serialize};

#[cfg(feature = "annotate")]
use crate::annotate;
#[cfg(feature = "annotate")]
use crate::engine;
use crate::locate;
use crate::model::{Location, TextUnit};
use rayon::prelude::*;

// ---------------------------------------------------------------------
// Unit wire format (input side)
// ---------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum FfiUnit {
    Time {
        text: String,
        start_ms: i64,
        end_ms: i64,
        source_index: i32,
    },
    Bbox {
        text: String,
        top: i32,
        left: i32,
        bottom: i32,
        right: i32,
        source_index: i32,
    },
    Cell {
        text: String,
        sheet: String,
        row: i32,
        col: i32,
        end_row: i32,
        end_col: i32,
        source_index: i32,
    },
    Selector {
        text: String,
        selector: String,
        source_index: i32,
    },
    Offset {
        text: String,
        offset_start: usize,
        offset_end: usize,
        source_index: i32,
    },
}

impl FfiUnit {
    fn into_text_unit(self) -> TextUnit {
        match self {
            FfiUnit::Time { text, start_ms, end_ms, source_index } => {
                TextUnit::new(text, Location::Time { start_ms, end_ms }, source_index)
            }
            FfiUnit::Bbox { text, top, left, bottom, right, source_index } => {
                TextUnit::new(text, Location::BBox { top, left, bottom, right }, source_index)
            }
            FfiUnit::Cell { text, sheet, row, col, end_row, end_col, source_index } => {
                TextUnit::new(text, Location::Cell { sheet, row, col, end_row, end_col }, source_index)
            }
            FfiUnit::Selector { text, selector, source_index } => {
                TextUnit::new(text, Location::Selector(selector), source_index)
            }
            FfiUnit::Offset { text, offset_start, offset_end, source_index } => {
                TextUnit::new(text, Location::Offset { start: offset_start, end: offset_end }, source_index)
            }
        }
    }
}

// ---------------------------------------------------------------------
// Shared FFI helpers
// ---------------------------------------------------------------------

/// Read a NUL-terminated C string (null pointer -> None).
unsafe fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
    }
}

/// Parse units JSON into `TextUnit`s (moves `text` out, avoiding a clone).
fn parse_units(json: &str) -> Option<Vec<TextUnit>> {
    let ffi_units: Vec<FfiUnit> = serde_json::from_str(json).ok()?;
    Some(ffi_units.into_iter().map(|u| u.into_text_unit()).collect())
}

/// Serialize a value to JSON and hand back a C string (null on failure).
fn json_to_c_string<T: Serialize>(value: &T) -> *mut c_char {
    serde_json::to_string(value)
        .ok()
        .and_then(|s| CString::new(s).ok())
        .map(|c| c.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// ---------------------------------------------------------------------
// ancorit_annotate / ancorit_free
// ---------------------------------------------------------------------

/// Align `units_json` onto `markdown` and return the annotated Markdown as a
/// NUL-terminated C string (caller frees with `ancorit_free`).
#[cfg(feature = "annotate")]
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_annotate(markdown_ptr: *const c_char, units_json_ptr: *const c_char) -> *mut c_char {
    let (markdown, units_json) =
        match (unsafe { cstr_to_string(markdown_ptr) }, unsafe { cstr_to_string(units_json_ptr) }) {
            (Some(md), Some(u)) => (md, u),
            _ => return std::ptr::null_mut(),
        };
    let units = match parse_units(&units_json) {
        Some(u) => u,
        None => return std::ptr::null_mut(),
    };

    let spans = engine::align(&markdown, &units, 0.5, 0.9);
    json_to_c_string(&annotate::annotate(&markdown, &spans))
}

/// Free a C string returned by any `ancorit_*` function.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_free(s: *mut c_char) {
    if !s.is_null() {
        unsafe { drop(CString::from_raw(s)) };
    }
}

// ---------------------------------------------------------------------
// Match wire format (output side)
// ---------------------------------------------------------------------

/// A single match: the target's location, serialized with a `kind` discriminator.
/// `coverage` is the matched fraction of the query (score / query length), for
/// callers to gate on confidence.
#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LocatedUnit {
    Time {
        source_index: i32,
        score: i32,
        coverage: f64,
        text: String,
        start_ms: i64,
        end_ms: i64,
    },
    Bbox {
        source_index: i32,
        score: i32,
        coverage: f64,
        text: String,
        top: i32,
        left: i32,
        bottom: i32,
        right: i32,
    },
    Cell {
        source_index: i32,
        score: i32,
        coverage: f64,
        text: String,
        sheet: String,
        row: i32,
        col: i32,
        end_row: i32,
        end_col: i32,
    },
    Selector {
        source_index: i32,
        score: i32,
        coverage: f64,
        text: String,
        selector: String,
    },
    Offset {
        source_index: i32,
        score: i32,
        coverage: f64,
        text: String,
        offset_start: usize,
        offset_end: usize,
    },
}

impl LocatedUnit {
    fn from_location(
        location: &Location,
        source_index: i32,
        score: i32,
        coverage: f64,
        text: &str,
    ) -> LocatedUnit {
        match location {
            Location::Time { start_ms, end_ms } => LocatedUnit::Time {
                source_index,
                score,
                coverage,
                text: text.to_string(),
                start_ms: *start_ms,
                end_ms: *end_ms,
            },
            Location::BBox { top, left, bottom, right } => LocatedUnit::Bbox {
                source_index,
                score,
                coverage,
                text: text.to_string(),
                top: *top,
                left: *left,
                bottom: *bottom,
                right: *right,
            },
            Location::Cell { sheet, row, col, end_row, end_col } => LocatedUnit::Cell {
                source_index,
                score,
                coverage,
                text: text.to_string(),
                sheet: sheet.clone(),
                row: *row,
                col: *col,
                end_row: *end_row,
                end_col: *end_col,
            },
            Location::Selector(s) => LocatedUnit::Selector {
                source_index,
                score,
                coverage,
                text: text.to_string(),
                selector: s.clone(),
            },
            Location::Offset { start, end } => LocatedUnit::Offset {
                source_index,
                score,
                coverage,
                text: text.to_string(),
                offset_start: *start,
                offset_end: *end,
            },
        }
    }
}

fn from_match(m: &locate::Match) -> LocatedUnit {
    LocatedUnit::from_location(&m.location, m.source_index, m.score, m.coverage, &m.text)
}

// ---------------------------------------------------------------------
// ancorit_locate / ancorit_locate_many
// ---------------------------------------------------------------------

/// Locate `context` (optionally with a `value` for sub-block precision) against
/// generic units and return matching locations as a JSON array.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate(
    units_json_ptr: *const c_char,
    context_ptr: *const c_char,
    value_ptr: *const c_char,
    precise: u8,
) -> *mut c_char {
    let (units_json, context, value) = match (
        unsafe { cstr_to_string(units_json_ptr) },
        unsafe { cstr_to_string(context_ptr) },
        unsafe { cstr_to_string(value_ptr) },
    ) {
        (Some(u), Some(c), Some(v)) => (u, c, v),
        _ => return std::ptr::null_mut(),
    };
    locate_impl(&units_json, &context, &value, precise != 0, locate::DEFAULT_VALUE_COVERAGE)
}

/// Like [`ancorit_locate`], but with an explicit value-coverage threshold.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate_with_coverage(
    units_json_ptr: *const c_char,
    context_ptr: *const c_char,
    value_ptr: *const c_char,
    precise: u8,
    value_coverage: f64,
) -> *mut c_char {
    let (units_json, context, value) = match (
        unsafe { cstr_to_string(units_json_ptr) },
        unsafe { cstr_to_string(context_ptr) },
        unsafe { cstr_to_string(value_ptr) },
    ) {
        (Some(u), Some(c), Some(v)) => (u, c, v),
        _ => return std::ptr::null_mut(),
    };
    locate_impl(&units_json, &context, &value, precise != 0, value_coverage)
}

fn locate_impl(
    units_json: &str,
    context: &str,
    value: &str,
    precise: bool,
    value_coverage: f64,
) -> *mut c_char {
    let units = match parse_units(units_json) {
        Some(u) => u,
        None => return std::ptr::null_mut(),
    };
    if units.is_empty() {
        return std::ptr::null_mut();
    }

    let prepared = locate::prepare_units(units);
    let matches = locate::locate_with_coverage(&prepared, context, value, precise, value_coverage);
    let located: Vec<LocatedUnit> = matches.iter().map(from_match).collect();
    json_to_c_string(&located)
}

/// Batch locate: `[{"context","value"}]` against generic units (units are
/// normalized once and reused across all queries).
#[derive(Deserialize)]
struct LocateQuery {
    context: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    precise: bool,
    #[serde(default = "default_value_coverage")]
    value_coverage: f64,
}

fn default_value_coverage() -> f64 {
    locate::DEFAULT_VALUE_COVERAGE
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
    let (units_json, queries_json) = match (
        unsafe { cstr_to_string(units_json_ptr) },
        unsafe { cstr_to_string(queries_json_ptr) },
    ) {
        (Some(u), Some(q)) => (u, q),
        _ => return std::ptr::null_mut(),
    };
    let units = match parse_units(&units_json) {
        Some(u) => u,
        None => return std::ptr::null_mut(),
    };
    let queries: Vec<LocateQuery> = match serde_json::from_str(&queries_json) {
        Ok(q) => q,
        Err(_) => return std::ptr::null_mut(),
    };

    let prepared = locate::prepare_units(units);
    let results: Vec<LocateQueryResult> = queries
        .par_iter()
        .map(|q| LocateQueryResult {
            context: q.context.clone(),
            value: q.value.clone(),
            matches: locate::locate_with_coverage(&prepared, &q.context, &q.value, q.precise, q.value_coverage)
                .iter()
                .map(from_match)
                .collect(),
        })
        .collect();

    json_to_c_string(&results)
}
