//! C ABI export layer for calling the alignment core from Java (FFM/JNI).
//!
//! The FFI surface is backend-agnostic: it accepts/returns generic units of the
//! shape `{"text","kind","source_index", ...kind-specific fields}`. OCR-engine
//! adapters live in the caller (e.g. Java's `PaddleOcr`).

use std::ffi::{c_char, CStr, CString};

use serde::{Deserialize, Serialize};

use crate::alignment::{encode, local_align, local_align_unicode, Alignment};
#[cfg(feature = "annotate")]
use crate::annotate;
#[cfg(feature = "annotate")]
use crate::engine;
use crate::model::{Location, TextUnit};
use crate::normalize::{folds_to_space, score_matrix_strict, strict, trim, ALIGN_ALPHABET_STRICT};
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

fn normalize_cps(text: &str) -> Vec<u32> {
    let nt = strict(text);
    trim(&nt).chars.iter().map(|&c| c as u32).collect()
}

/// Like `normalize_cps`, but keeps leading/trailing spaces. Used for units, so
/// a unit whose text ends with a space carries that separator into the
/// full-document concatenation (the caller encodes inter-word spacing in the
/// text, rather than the concat guessing it).
///
/// `strict` drops a leading foldable char (`:18665020931` → `18665020931`) while
/// the same char mid-context folds to a space (`电话:18665020931` → `电话 18665020931`).
/// Fold a leading foldable char back into one leading space so a unit stays
/// consistent with the identical punctuation inside a context.
fn normalize_unit(text: &str) -> Vec<u32> {
    let nt = strict(text);
    let leading_fold = text.chars().next().map(folds_to_space).unwrap_or(false);
    if leading_fold {
        let mut v = Vec::with_capacity(nt.chars.len() + 1);
        v.push(' ' as u32);
        v.extend(nt.chars.iter().map(|&c| c as u32));
        v
    } else {
        nt.chars.iter().map(|&c| c as u32).collect()
    }
}

/// 双路径局部对齐：两条序列都纯 ASCII 时走 byte 密集矩阵（更快、cache 更好），
/// 否则回落到 Unicode 码点路径。归一化后的字母表只有 27 个字符（a-z0-9 空格），
/// encode 成 0..26 的 byte 索引，评分矩阵与 `local_align_unicode` 的 unicode_match
/// 完全等价（相同 +1、不同 -1）。
fn local_align_auto(a: &[u32], b: &[u32], gap_open: i32, gap_extend: i32) -> Alignment {
    let a_ascii = a.iter().all(|&c| c < 0x80);
    let b_ascii = b.iter().all(|&c| c < 0x80);
    if a_ascii && b_ascii {
        let ea = encode(&u32_to_string(a), ALIGN_ALPHABET_STRICT);
        let eb = encode(&u32_to_string(b), ALIGN_ALPHABET_STRICT);
        local_align(&ea, &eb, score_matrix_strict(), gap_open, gap_extend)
    } else {
        local_align_unicode(a, b, gap_open, gap_extend)
    }
}

fn u32_to_string(s: &[u32]) -> String {
    s.iter().map(|&c| char::from_u32(c).unwrap()).collect()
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
        // Keep the unit's own spaces: inter-word spacing is carried in the text
        // (the caller appends a trailing space when the original has one), so
        // the concatenation must not inject extra separators.
        let cps = normalize_unit(&u.text);
        if cps.is_empty() {
            norm_units.push(NormUnit {
                unit: u,
                cps,
                full_start: full.len(),
                full_end: full.len(),
            });
            continue;
        }
        let start = full.len();
        full.extend_from_slice(&cps);
        let end = full.len();
        norm_units.push(NormUnit { unit: u, cps, full_start: start, full_end: end });
    }
    // A trailing space on the last unit is a dangling separator; drop it.
    while full.last() == Some(&(' ' as u32)) {
        full.pop();
    }
    Prepared { units: norm_units, full }
}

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

/// Minimum value coverage for precise sub-block estimation: the fraction of the
/// value's normalized length that must align inside a unit before we trust the
/// character-proportional estimate. Tolerates light LLM rewrites.
const VALUE_COVERAGE_THRESHOLD: f64 = 0.8;

/// Locate one `{context, value}` against pre-normalized units.
///
/// - With `precise` and a `value`: return the value's precise bbox
///   (character-proportional estimate inside the single unit that largely
///   contains it); if the value spans units, fall back to block-level.
/// - Otherwise: return every unit whose span overlaps the matched context
///   region (block-level bboxes).
fn locate_one(prepared: &Prepared, context: &str, value: &str, precise: bool) -> Vec<LocatedUnit> {
    let q = normalize_cps(context);
    let v = normalize_cps(value);
    if q.is_empty() || prepared.full.is_empty() {
        return Vec::new();
    }

    let aln = local_align_auto(&prepared.full, &q, -2, -2);
    if aln.score <= 0 {
        return Vec::new();
    }
    let start = aln.a_start() as usize;
    let end = aln.a_end() as usize;
    // Context coverage (fraction of the context matched in the full document),
    // rounded for a clean JSON value; used as the confidence for block-level results.
    let ctx_coverage = (aln.score as f64 / q.len().max(1) as f64 * 1000.0).round() / 1000.0;

    // With precise estimation enabled and a value: align the value against the
    // context's matched slice (so a repeated value resolves to the occurrence the
    // context points at), then return every unit the value's span covers.
    if precise && !v.is_empty() {
        let ctx_slice = &prepared.full[start..end];
        if !ctx_slice.is_empty() {
            let val_aln = local_align_auto(ctx_slice, &v, -2, -2);
            let val_coverage = val_aln.score as f64 / v.len().max(1) as f64;
            if val_coverage >= VALUE_COVERAGE_THRESHOLD {
                // Value span in the full-document sequence.
                let v_start = start + val_aln.a_start() as usize;
                let v_end = start + val_aln.a_end() as usize;
                let cov = (val_coverage * 1000.0).round() / 1000.0;

                let mut result = Vec::new();
                for nu in &prepared.units {
                    if nu.cps.is_empty() || nu.full_start >= nu.full_end {
                        continue;
                    }
                    if nu.full_start < v_end && nu.full_end > v_start {
                        result.push(LocatedUnit::from_location(
                            &nu.unit.location,
                            nu.unit.source_index,
                            val_aln.score,
                            cov,
                            &nu.unit.text,
                        ));
                    }
                }

                // If the value sits inside a single unit (block-level source),
                // sharpen that one bbox to the value's sub-box.
                if result.len() == 1 {
                    if let Some(nu) = prepared.units.iter().find(|nu| {
                        !nu.cps.is_empty()
                            && nu.full_start < v_end
                            && nu.full_end > v_start
                    }) {
                        let unit_aln = local_align_auto(&nu.cps, &v, -2, -2);
                        if let Some((top, left, bottom, right)) =
                            estimate_bbox(&nu.unit.location, nu.cps.len(), &unit_aln)
                        {
                            if let LocatedUnit::Bbox { top: t, left: l, bottom: b, right: r, .. } =
                                &mut result[0]
                            {
                                *t = top;
                                *l = left;
                                *b = bottom;
                                *r = right;
                            }
                        }
                    }
                }

                if !result.is_empty() {
                    return result;
                }
            }
        }
        // Value didn't reach the coverage threshold: fall through to block-level.
    }

    // Without a value (or value fallback): return every unit the context covers.
    let mut result = Vec::new();
    for nu in &prepared.units {
        if nu.cps.is_empty() || nu.full_start >= nu.full_end {
            continue;
        }
        if nu.full_start < end && nu.full_end > start {
            result.push(LocatedUnit::from_location(
                &nu.unit.location,
                nu.unit.source_index,
                aln.score,
                ctx_coverage,
                &nu.unit.text,
            ));
        }
    }
    result
}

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
    let units = match parse_units(&units_json) {
        Some(u) => u,
        None => return std::ptr::null_mut(),
    };
    if units.is_empty() {
        return std::ptr::null_mut();
    }

    let norm = prepare_units(units);
    json_to_c_string(&locate_one(&norm, &context, &value, precise != 0))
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
        .par_iter()
        .map(|q| LocateQueryResult {
            context: q.context.clone(),
            value: q.value.clone(),
            matches: locate_one(&norm, &q.context, &q.value, q.precise),
        })
        .collect();

    json_to_c_string(&results)
}
