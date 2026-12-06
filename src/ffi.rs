//! C ABI export layer for calling the alignment core from Java (FFM/JNI).
//!
//! The FFI surface is backend-agnostic: it accepts/returns generic units of the
//! shape `{"text","kind","source_index", ...kind-specific fields}`. OCR-engine
//! adapters live in the caller (e.g. Java's `PaddleOcr`).

use std::ffi::{c_char, CStr, CString};

use serde::{Deserialize, Serialize};

use crate::alignment::{local_align_unicode, Alignment};
#[cfg(feature = "annotate")]
use crate::annotate;
#[cfg(feature = "annotate")]
use crate::engine;
use crate::model::{Location, TextUnit};
use crate::normalize::{strict, trim};

// ---------------------------------------------------------------------
// Unit wire format (input side)
// ---------------------------------------------------------------------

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
    Some(
        ffi_units
            .into_iter()
            .map(|u| {
                let loc = to_location(&u);
                TextUnit::new(u.text, loc, u.source_index)
            })
            .collect(),
    )
}

/// Serialize a value to JSON and hand back a C string (null on failure).
fn json_to_c_string<T: Serialize>(value: &T) -> *mut c_char {
    serde_json::to_string(value)
        .ok()
        .and_then(|s| CString::new(s).ok())
        .map(|c| c.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn normalize_cps(text: &str) -> Vec<u32> {
    let nt = strict(text);
    trim(&nt).chars.iter().map(|&c| c as u32).collect()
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
// Locate (single + batch)
// ---------------------------------------------------------------------

/// A pre-normalized unit: the original `TextUnit` plus its code-point sequence
/// and its span in the concatenated full-document sequence, computed once so
/// batch queries don't re-normalize the whole document.
struct NormUnit {
    unit: TextUnit,
    cps: Vec<u32>,
    full_start: usize,
    full_end: usize,
}

/// Pre-normalized units plus the full-document concatenation, used as a
/// fallback when a context spans multiple units.
struct Prepared {
    units: Vec<NormUnit>,
    full: Vec<u32>,
}

fn prepare_units(units: Vec<TextUnit>) -> Prepared {
    let mut units = units;
    units.sort_by_key(|u| u.source_index);

    let mut full: Vec<u32> = Vec::new();
    let mut norm_units = Vec::new();
    for u in units {
        let cps = normalize_cps(&u.text);
        if cps.is_empty() {
            norm_units.push(NormUnit {
                unit: u,
                cps,
                full_start: full.len(),
                full_end: full.len(),
            });
            continue;
        }
        if !full.is_empty() {
            full.push(' ' as u32); // separator between adjacent units
        }
        let start = full.len();
        full.extend_from_slice(&cps);
        let end = full.len();
        norm_units.push(NormUnit { unit: u, cps, full_start: start, full_end: end });
    }
    Prepared { units: norm_units, full }
}

/// A single match: the unit's location (block-level) plus, for bbox units with
/// a value, a character-proportional sub-block estimate.
#[derive(Serialize, Clone, Default)]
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
        ..Default::default()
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

/// Character-proportional sub-block estimate, reusing an already-computed
/// alignment (bbox backend only; other backends have no finer unit to split).
fn estimate_bbox(location: &Location, total: usize, aln: &Alignment) -> Option<(i32, i32, i32, i32)> {
    let (top, left, bottom, right) = match location {
        Location::BBox { top, left, bottom, right } => (*top, *left, *bottom, *right),
        _ => return None,
    };
    let total = total.max(1) as f64;
    let s = aln.a_start() as f64 / total;
    let e = aln.a_end() as f64 / total;
    let width = (right - left) as f64;
    let vl = left as f64 + s * width;
    let vr = left as f64 + e * width;
    Some((top, vl.round() as i32, bottom, vr.round() as i32))
}

/// Full-document fallback: align `context` (already normalized as `q`) against
/// the concatenation of all units, then return every unit whose span overlaps
/// the matched region. This handles a context that spans multiple units.
fn locate_across_units(prepared: &Prepared, q: &[u32], v: &[u32]) -> Vec<LocatedUnit> {
    if q.is_empty() || prepared.full.is_empty() {
        return Vec::new();
    }
    let aln = local_align_unicode(&prepared.full, q, -2, -2);
    if aln.score <= 0 {
        return Vec::new();
    }
    let start = aln.a_start() as usize;
    let end = aln.a_end() as usize;

    let mut result = Vec::new();
    for nu in &prepared.units {
        if nu.cps.is_empty() || nu.full_start >= nu.full_end {
            continue;
        }
        // Overlap: this unit's span intersects [start, end).
        if nu.full_start < end && nu.full_end > start {
            let mut lu = to_located(&nu.unit.location, nu.unit.source_index, aln.score, &nu.unit.text);
            // If a value is given, pin-point it inside whichever unit fully contains it.
            if !v.is_empty() {
                let val_aln = local_align_unicode(&nu.cps, v, -2, -2);
                if (val_aln.score as usize) >= v.len() {
                    if let Some((vt, vl, vb, vr)) = estimate_bbox(&nu.unit.location, nu.cps.len(), &val_aln) {
                        lu.value_top = Some(vt);
                        lu.value_left = Some(vl);
                        lu.value_bottom = Some(vb);
                        lu.value_right = Some(vr);
                    }
                }
            }
            result.push(lu);
        }
    }
    result
}

/// Locate one `{context, value}` against pre-normalized units, best match first.
///
/// `context` disambiguates which unit; `value` (optional) pin-points a sub-span
/// inside it. Each unit's normalized sequence is aligned at most once per query.
fn locate_one(prepared: &Prepared, context: &str, value: &str) -> Vec<LocatedUnit> {
    let q = normalize_cps(context);
    let v = normalize_cps(value);
    let query = if v.is_empty() { &q } else { &v };

    let mut matches = Vec::new();
    for nu in &prepared.units {
        if nu.cps.is_empty() {
            continue;
        }

        // When a separate value is given, the context must also match this unit
        // (disambiguation); otherwise a single align does both jobs.
        let aln = if !v.is_empty() && !q.is_empty() {
            if (local_align_unicode(&nu.cps, &q, -2, -2).score as usize) < q.len() {
                continue;
            }
            local_align_unicode(&nu.cps, query, -2, -2)
        } else {
            local_align_unicode(&nu.cps, query, -2, -2)
        };
        if aln.score <= 0 {
            continue;
        }

        let mut lu = to_located(&nu.unit.location, nu.unit.source_index, aln.score, &nu.unit.text);
        if !v.is_empty() {
            if let Some((vt, vl, vb, vr)) = estimate_bbox(&nu.unit.location, nu.cps.len(), &aln) {
                lu.value_top = Some(vt);
                lu.value_left = Some(vl);
                lu.value_bottom = Some(vb);
                lu.value_right = Some(vr);
            }
        }
        matches.push(lu);
    }

    matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.source_index.cmp(&b.source_index)));

    // Full matches (score >= query length) within a single unit.
    let query_len = query.len();
    let full: Vec<LocatedUnit> = matches
        .iter()
        .filter(|m| m.score as usize >= query_len)
        .cloned()
        .collect();
    if !full.is_empty() {
        return full;
    }

    // Fallback: the context may span multiple units. Align it against the
    // full-document concatenation and return every overlapping unit.
    let across = locate_across_units(prepared, &q, &v);
    if !across.is_empty() {
        return across;
    }

    // Last resort: the single best (possibly partial) match.
    matches.into_iter().take(1).collect()
}

/// Locate `context` (optionally with a `value` for sub-block precision) against
/// generic units and return matching locations as a JSON array.
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_locate(
    units_json_ptr: *const c_char,
    context_ptr: *const c_char,
    value_ptr: *const c_char,
) -> *mut c_char {
    let (units_json, context, value) = match (
        unsafe { cstr_to_string(units_json_ptr) },
        unsafe { cstr_to_string(context_ptr) },
        unsafe { cstr_to_string(value_ptr) },
    ) {
        (Some(u), Some(c), Some(v)) => (u, c, v),
        _ => return std::ptr::null_mut(),
    };
    let units = match parse_units(&units_json) {
        Some(u) => u,
        None => return std::ptr::null_mut(),
    };
    if units.is_empty() {
        return std::ptr::null_mut();
    }

    let norm = prepare_units(units);
    json_to_c_string(&locate_one(&norm, &context, &value))
}

/// Batch locate: `[{"context","value"}]` against generic units (units are
/// normalized once and reused across all queries).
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

    let norm = prepare_units(units);
    let results: Vec<LocateQueryResult> = queries
        .iter()
        .map(|q| LocateQueryResult {
            context: q.context.clone(),
            value: q.value.clone(),
            matches: locate_one(&norm, &q.context, &q.value),
        })
        .collect();

    json_to_c_string(&results)
}
