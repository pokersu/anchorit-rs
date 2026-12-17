//! C ABI export layer for calling the alignment core from Java (FFM/JNI).
//!
//! The FFI surface is backend-agnostic: it accepts/returns generic units of the
//! shape `{"text","kind","source_index", ...kind-specific fields}`. OCR-engine
//! adapters live in the caller (e.g. Java's `PaddleOcr`). Locate/alignment logic
//! lives in `crate::locate`; this file only translates between C strings / JSON
//! and Rust types.

use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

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

/// Wire unit: `text` + `source_index` + the flattened `Location` (`kind` tag
/// and its fields). The Location codec lives in `model.rs`.
#[derive(Deserialize)]
struct FfiUnit {
    text: String,
    source_index: i32,
    #[serde(flatten)]
    location: Location,
}

impl FfiUnit {
    fn into_text_unit(self) -> TextUnit {
        TextUnit::new(self.text, self.location, self.source_index)
    }
}

// ---------------------------------------------------------------------
// Shared FFI helpers
// ---------------------------------------------------------------------

/// Run an FFI body, converting a panic (bad input, invariant violation) into a
/// null return instead of unwinding across `extern "C"` and aborting the host.
fn ffi_guard<F: FnOnce() -> *mut c_char>(f: F) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(std::ptr::null_mut())
}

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
    ffi_guard(|| {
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
    })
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

/// A single match: the target's location, serialized with a `kind`
/// discriminator. `coverage` is the matched fraction of the query
/// (score / query length), for callers to gate on confidence.
#[derive(Serialize)]
struct LocatedUnit {
    source_index: i32,
    score: i32,
    coverage: f64,
    text: String,
    #[serde(flatten)]
    location: Location,
}

fn from_match(m: locate::Match) -> LocatedUnit {
    LocatedUnit {
        source_index: m.source_index,
        score: m.score,
        coverage: m.coverage,
        text: m.text,
        location: m.location,
    }
}

// ---------------------------------------------------------------------
// ancorit_locate / ancorit_locate_many
// ---------------------------------------------------------------------

/// Locate `context` (optionally with a `value` for sub-block precision) against
/// generic units and return matching locations as a JSON array.
///
/// `fallback_to_context`: when the value cannot be reliably located (coverage
/// below threshold / no hit), `true` falls back to the block-level context
/// result; `false` returns an empty array.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate(
    units_json_ptr: *const c_char,
    context_ptr: *const c_char,
    value_ptr: *const c_char,
    precise: u8,
    fallback_to_context: u8,
) -> *mut c_char {
    ffi_guard(|| {
        let (units_json, context, value) = match (
            unsafe { cstr_to_string(units_json_ptr) },
            unsafe { cstr_to_string(context_ptr) },
            unsafe { cstr_to_string(value_ptr) },
        ) {
            (Some(u), Some(c), Some(v)) => (u, c, v),
            _ => return std::ptr::null_mut(),
        };
        locate_impl(
            &units_json,
            &context,
            &value,
            precise != 0,
            locate::DEFAULT_VALUE_COVERAGE,
            fallback_to_context != 0,
        )
    })
}

/// Like [`ancorit_locate`], but with an explicit value-coverage threshold.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate_with_coverage(
    units_json_ptr: *const c_char,
    context_ptr: *const c_char,
    value_ptr: *const c_char,
    precise: u8,
    value_coverage: f64,
    fallback_to_context: u8,
) -> *mut c_char {
    ffi_guard(|| {
        let (units_json, context, value) = match (
            unsafe { cstr_to_string(units_json_ptr) },
            unsafe { cstr_to_string(context_ptr) },
            unsafe { cstr_to_string(value_ptr) },
        ) {
            (Some(u), Some(c), Some(v)) => (u, c, v),
            _ => return std::ptr::null_mut(),
        };
        locate_impl(
            &units_json,
            &context,
            &value,
            precise != 0,
            value_coverage,
            fallback_to_context != 0,
        )
    })
}

fn locate_impl(
    units_json: &str,
    context: &str,
    value: &str,
    precise: bool,
    value_coverage: f64,
    fallback_to_context: bool,
) -> *mut c_char {
    let units = match parse_units(units_json) {
        Some(u) => u,
        None => return std::ptr::null_mut(),
    };
    if units.is_empty() {
        return std::ptr::null_mut();
    }

    let prepared = locate::prepare_units(units);
    let matches = locate::locate_with_coverage(
        &prepared,
        context,
        value,
        precise,
        value_coverage,
        fallback_to_context,
    );
    let located: Vec<LocatedUnit> = matches.into_iter().map(from_match).collect();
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
    /// Value 不确定时是否退化为 context 的块级结果（省略时默认 true，保持旧行为）。
    #[serde(default = "default_fallback_to_context")]
    fallback_to_context: bool,
}

fn default_value_coverage() -> f64 {
    locate::DEFAULT_VALUE_COVERAGE
}

fn default_fallback_to_context() -> bool {
    true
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
    ffi_guard(|| {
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
                matches: locate::locate_with_coverage(
                    &prepared,
                    &q.context,
                    &q.value,
                    q.precise,
                    q.value_coverage,
                    q.fallback_to_context,
                )
                .into_iter()
                .map(from_match)
                .collect(),
            })
            .collect();

        json_to_c_string(&results)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_units_all_kinds() {
        let json = r#"[
            {"kind":"time","text":"a","start_ms":1,"end_ms":2,"source_index":0},
            {"kind":"bbox","text":"b","top":1,"left":2,"bottom":3,"right":4,"source_index":1},
            {"kind":"cell","text":"c","sheet":"S","row":1,"col":2,"end_row":3,"end_col":4,"source_index":2},
            {"kind":"selector","text":"d","selector":"p:nth-child(2)","source_index":3},
            {"kind":"offset","text":"e","offset_start":5,"offset_end":9,"source_index":4}
        ]"#;
        let units = parse_units(json).expect("parse all unit kinds");
        assert_eq!(units.len(), 5);
        assert_eq!(units[0].location, Location::Time { start_ms: 1, end_ms: 2 });
        assert_eq!(units[1].location, Location::BBox { top: 1, left: 2, bottom: 3, right: 4 });
        assert_eq!(
            units[2].location,
            Location::Cell { sheet: "S".into(), row: 1, col: 2, end_row: 3, end_col: 4 }
        );
        assert_eq!(units[3].location, Location::Selector("p:nth-child(2)".into()));
        assert_eq!(units[4].location, Location::Offset { start: 5, end: 9 });
    }

    #[test]
    fn located_unit_wire_format() {
        let selector = locate::Match {
            location: Location::Selector("p:nth-child(2)".into()),
            source_index: 3,
            text: "x".into(),
            score: 5,
            coverage: 0.5,
        };
        let v = serde_json::to_value(from_match(selector)).unwrap();
        assert_eq!(v["kind"], "selector");
        assert_eq!(v["selector"], "p:nth-child(2)");
        assert_eq!(v["source_index"], 3);
        assert_eq!(v["text"], "x");

        let offset = locate::Match {
            location: Location::Offset { start: 1, end: 4 },
            source_index: 2,
            text: "y".into(),
            score: 3,
            coverage: 1.0,
        };
        let v = serde_json::to_value(from_match(offset)).unwrap();
        assert_eq!(v["kind"], "offset");
        assert_eq!(v["offset_start"], 1);
        assert_eq!(v["offset_end"], 4);
    }

    #[test]
    fn ffi_guard_turns_panic_into_null() {
        let p = ffi_guard(|| panic!("boom"));
        assert!(p.is_null());
    }
}
