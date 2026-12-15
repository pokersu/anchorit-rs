//! 定位核心：units + context/value → 命中列表。
//!
//! 与 FFI/序列化解耦——输入预归一化的 units 和查询，返回细化的 `Match`
//! （location 已按 precise 模式细化为值级），供 `ffi.rs` 和其他 Rust 代码复用。

use crate::alignment::{encode, local_align, local_align_unicode, Alignment};
use crate::model::{Location, TextUnit};
use crate::normalize::{folds_to_space, score_matrix_strict, strict, trim, ALIGN_ALPHABET_STRICT};

/// 值级细化的默认覆盖率阈值。
/// 0.5 容忍单空格/标点增删这类常见 LLM 改写（一个 gap 扣 2 分对短 value 影响很大）。
pub const DEFAULT_VALUE_COVERAGE: f64 = 0.5;

/// 一个命中：细化的 location（precise 模式下是值级）+ 定位元数据。
#[derive(Debug, Clone)]
pub struct Match {
    pub location: Location,
    pub source_index: i32,
    pub text: String,
    pub score: i32,
    pub coverage: f64,
}

/// 预归一化的 unit：原始 `TextUnit` + 码点序列 + 码点→原文字节映射 + 在全文中的区间。
struct NormUnit {
    unit: TextUnit,
    cps: Vec<u32>,
    /// `cps[i]` -> byte offset into `unit.text` (length `cps.len()+1`, sentinel).
    source_map: Vec<usize>,
    full_start: usize,
    full_end: usize,
}

/// 预归一化的 units + 拼接后的全文序列，供多次查询复用。
pub struct Prepared {
    units: Vec<NormUnit>,
    full: Vec<u32>,
}

fn normalize_cps(text: &str) -> Vec<u32> {
    let nt = strict(text);
    trim(&nt).chars.iter().map(|&c| c as u32).collect()
}

/// Like `normalize_cps`, but keeps leading/trailing spaces and also returns a
/// code-point → source-byte map, so value-level spans can be mapped back to
/// original character offsets.
fn normalize_unit_with_map(text: &str) -> (Vec<u32>, Vec<usize>) {
    let nt = strict(text);
    let leading_fold = text.chars().next().map(folds_to_space).unwrap_or(false);
    if leading_fold {
        let mut cps = Vec::with_capacity(nt.chars.len() + 1);
        cps.push(' ' as u32);
        cps.extend(nt.chars.iter().map(|&c| c as u32));
        // The synthetic leading space has no source char; map it to byte 0.
        let mut map = Vec::with_capacity(nt.source_map.len() + 1);
        map.push(0);
        map.extend(nt.source_map.iter().copied());
        (cps, map)
    } else {
        let cps = nt.chars.iter().map(|&c| c as u32).collect();
        (cps, nt.source_map.clone())
    }
}

/// 双路径局部对齐：两条序列都纯 ASCII 时走 byte 密集矩阵（更快、cache 更好），
/// 否则回落到 Unicode 码点路径。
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

pub fn prepare_units(units: Vec<TextUnit>) -> Prepared {
    let mut units = units;
    units.sort_by_key(|u| u.source_index);

    let mut full: Vec<u32> = Vec::new();
    let mut norm_units = Vec::new();
    for u in units {
        // Keep the unit's own spaces: inter-word spacing is carried in the text
        // (the caller appends a trailing space when the original has one), so
        // the concatenation must not inject extra separators.
        let (cps, source_map) = normalize_unit_with_map(&u.text);
        if cps.is_empty() {
            norm_units.push(NormUnit {
                unit: u,
                cps,
                source_map,
                full_start: full.len(),
                full_end: full.len(),
            });
            continue;
        }
        let start = full.len();
        full.extend_from_slice(&cps);
        let end = full.len();
        norm_units.push(NormUnit { unit: u, cps, source_map, full_start: start, full_end: end });
    }
    // A trailing space on the last unit is a dangling separator; drop it.
    while full.last() == Some(&(' ' as u32)) {
        full.pop();
    }
    Prepared { units: norm_units, full }
}

/// Character-proportional sub-block estimate (bbox backend only).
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

/// 定位一个 `{context, value}` 查询。
///
/// - precise 且有 value：返回 value 覆盖的 unit，location 细化为值级
///   （offset → value 的 char 区间；bbox → 字符比例估算的子框）。
/// - 否则：返回 context 覆盖的 unit（块级 location）。
pub fn locate(prepared: &Prepared, context: &str, value: &str, precise: bool) -> Vec<Match> {
    locate_with_coverage(prepared, context, value, precise, DEFAULT_VALUE_COVERAGE)
}

/// 同 [`locate`]，但值级细化的覆盖率阈值由调用方指定。
pub fn locate_with_coverage(
    prepared: &Prepared,
    context: &str,
    value: &str,
    precise: bool,
    value_coverage: f64,
) -> Vec<Match> {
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
    // Context coverage, rounded for a clean JSON value; confidence for block-level results.
    let ctx_coverage = (aln.score as f64 / q.len().max(1) as f64 * 1000.0).round() / 1000.0;

    if precise && !v.is_empty() {
        let ctx_slice = &prepared.full[start..end];
        if !ctx_slice.is_empty() {
            let val_aln = local_align_auto(ctx_slice, &v, -2, -2);
            let val_coverage = val_aln.score as f64 / v.len().max(1) as f64;
            if val_coverage >= value_coverage {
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
                        let mut location = nu.unit.location.clone();
                        // Offset 值级细化：改写为 value 在 unit 文本内的 char 区间。
                        if let Location::Offset { start: os, end: oe } = &mut location {
                            let cs = v_start.max(nu.full_start) - nu.full_start;
                            let ce = v_end.min(nu.full_end) - nu.full_start;
                            if cs < ce {
                                let bs = nu.source_map[cs];
                                let be = nu.source_map[ce];
                                *os = nu.unit.text[..bs].chars().count();
                                *oe = nu.unit.text[..be].chars().count();
                            }
                        }
                        result.push(Match {
                            location,
                            source_index: nu.unit.source_index,
                            text: nu.unit.text.clone(),
                            score: val_aln.score,
                            coverage: cov,
                        });
                    }
                }

                // 单 unit 命中时，把 bbox 细化为 value 的子框。
                if result.len() == 1 {
                    if let Some(nu) = prepared.units.iter().find(|nu| {
                        !nu.cps.is_empty() && nu.full_start < v_end && nu.full_end > v_start
                    }) {
                        let unit_aln = local_align_auto(&nu.cps, &v, -2, -2);
                        if let Some((top, left, bottom, right)) =
                            estimate_bbox(&nu.unit.location, nu.cps.len(), &unit_aln)
                        {
                            if let Location::BBox { top: t, left: l, bottom: b, right: r } =
                                &mut result[0].location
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
        // Value 未达覆盖率阈值：退化为块级。
    }

    // 块级：返回 context 覆盖的所有 unit。
    let mut result = Vec::new();
    for nu in &prepared.units {
        if nu.cps.is_empty() || nu.full_start >= nu.full_end {
            continue;
        }
        if nu.full_start < end && nu.full_end > start {
            result.push(Match {
                location: nu.unit.location.clone(),
                source_index: nu.unit.source_index,
                text: nu.unit.text.clone(),
                score: aln.score,
                coverage: ctx_coverage,
            });
        }
    }
    result
}
