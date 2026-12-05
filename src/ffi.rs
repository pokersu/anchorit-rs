//! C ABI export layer for calling the alignment core from Java (FFM/JNI).

use std::ffi::{c_char, CStr, CString};

use serde::Deserialize;

use crate::annotate;
use crate::engine;
use crate::model::{Location, TextUnit};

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
