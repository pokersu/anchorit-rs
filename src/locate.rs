//! 定位核心：units + context/value → 命中列表。
//!
//! 与 FFI/序列化解耦——输入预归一化的 units 和查询，返回细化的 `Match`
//! （location 已按 precise 模式细化为值级），供 `ffi.rs` 和其他 Rust 代码复用。

use crate::alignment::Alignment;
use crate::model::{Location, TextUnit};
use crate::normalize::{folds_to_space, strict, trim};
use crate::sequence::{self, Seq};

const GAP_OPEN: i32 = -2;
const GAP_EXTEND: i32 = -2;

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

/// 预归一化的 unit：原始 `TextUnit` + 预编码序列 + 码点→原文字节映射 + 在全文中的区间。
struct NormUnit {
    unit: TextUnit,
    seq: Seq,
    /// `seq[i]` -> byte offset into `unit.text` (length `seq.len()+1`, sentinel).
    source_map: Vec<usize>,
    full_start: usize,
    full_end: usize,
}

/// 预归一化的 units + 拼接后的全文序列，供多次查询复用。
pub struct Prepared {
    units: Vec<NormUnit>,
    full: Seq,
}

fn normalize_seq(text: &str) -> Seq {
    let nt = strict(text);
    Seq::from_chars(&trim(&nt).chars)
}

/// Like `normalize_seq`, but keeps leading/trailing spaces and also returns a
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

/// 局部对齐：两条预编码序列都走共享的 ASCII/Unicode 双路径分派。
fn local_align_auto(a: &Seq, b: &Seq) -> Alignment {
    sequence::local_align(a, b, false, GAP_OPEN, GAP_EXTEND)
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
                seq: Seq::Ascii(Vec::new()),
                source_map,
                full_start: full.len(),
                full_end: full.len(),
            });
            continue;
        }
        let start = full.len();
        full.extend_from_slice(&cps);
        let end = full.len();
        let seq = Seq::from_cps(&cps);
        norm_units.push(NormUnit { unit: u, seq, source_map, full_start: start, full_end: end });
    }
    // A trailing space on the last unit is a dangling separator; drop it.
    while full.last() == Some(&(' ' as u32)) {
        full.pop();
    }
    Prepared { units: norm_units, full: Seq::from_cps(&full) }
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
/// - `fallback_to_context`：当 value 无法可靠定位（覆盖率低于阈值或无命中）时，
///   `true` 退化为 context 的块级结果；`false` 直接返回空结果。
pub fn locate(
    prepared: &Prepared,
    context: &str,
    value: &str,
    precise: bool,
    fallback_to_context: bool,
) -> Vec<Match> {
    locate_with_coverage(
        prepared,
        context,
        value,
        precise,
        DEFAULT_VALUE_COVERAGE,
        fallback_to_context,
    )
}

/// 同 [`locate`]，但值级细化的覆盖率阈值由调用方指定。
pub fn locate_with_coverage(
    prepared: &Prepared,
    context: &str,
    value: &str,
    precise: bool,
    value_coverage: f64,
    fallback_to_context: bool,
) -> Vec<Match> {
    let q = normalize_seq(context);
    let v = normalize_seq(value);
    if q.is_empty() || prepared.full.is_empty() {
        return Vec::new();
    }

    let aln = local_align_auto(&prepared.full, &q);
    if aln.score <= 0 {
        return Vec::new();
    }
    let start = aln.a_start() as usize;
    let end = aln.a_end() as usize;
    // Context coverage, rounded for a clean JSON value; confidence for block-level results.
    let ctx_coverage = (aln.score as f64 / q.len().max(1) as f64 * 1000.0).round() / 1000.0;

    if precise && !v.is_empty() {
        let ctx_slice = prepared.full.slice(start, end);
        if !ctx_slice.is_empty() {
            let val_aln = local_align_auto(&ctx_slice, &v);
            let val_coverage = val_aln.score as f64 / v.len().max(1) as f64;
            if val_coverage >= value_coverage {
                // Value span in the full-document sequence.
                let v_start = start + val_aln.a_start() as usize;
                let v_end = start + val_aln.a_end() as usize;
                let cov = (val_coverage * 1000.0).round() / 1000.0;

                let mut result = Vec::new();
                for nu in &prepared.units {
                    if nu.seq.is_empty() || nu.full_start >= nu.full_end {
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
                        !nu.seq.is_empty() && nu.full_start < v_end && nu.full_end > v_start
                    }) {
                        let unit_aln = local_align_auto(&nu.seq, &v);
                        if let Some((top, left, bottom, right)) =
                            estimate_bbox(&nu.unit.location, nu.seq.len(), &unit_aln)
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
        // Value 未达覆盖率阈值 / 无命中：value 不确定。
        if !fallback_to_context {
            return Vec::new();
        }
        // fallback_to_context=true：退化为块级。
    }

    // 块级：返回 context 覆盖的所有 unit。
    let mut result = Vec::new();
    for nu in &prepared.units {
        if nu.seq.is_empty() || nu.full_start >= nu.full_end {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Prepared {
        prepare_units(vec![
            TextUnit::new("现居地：广州市", Location::Offset { start: 0, end: 7 }, 0),
            TextUnit::new(" 电话：13800138000", Location::Offset { start: 7, end: 20 }, 1),
        ])
    }

    #[test]
    fn uncertain_value_falls_back_to_context_when_enabled() {
        let p = sample();
        let ctx = "现居地：广州市 电话：13800138000";
        let with_fallback = locate(&p, ctx, "完全不存在的值", true, true);
        assert_eq!(with_fallback.len(), 2);
        let without_fallback = locate(&p, ctx, "完全不存在的值", true, false);
        assert!(without_fallback.is_empty());
    }

    #[test]
    fn certain_value_ignores_fallback_flag() {
        let p = sample();
        let ctx = "现居地：广州市 电话：13800138000";
        let a = locate(&p, ctx, "广州市", true, true);
        let b = locate(&p, ctx, "广州市", true, false);
        assert_eq!(a.len(), 1);
        assert_eq!(a.len(), b.len());
        assert_eq!(a[0].location, b[0].location);
        assert_eq!(a[0].source_index, b[0].source_index);
    }

    #[test]
    fn non_precise_or_empty_value_returns_context_regardless_of_fallback() {
        let p = sample();
        let ctx = "现居地：广州市 电话：13800138000";
        assert_eq!(locate(&p, ctx, "广州市", false, false).len(), 2);
        assert_eq!(locate(&p, ctx, "", true, false).len(), 2);
    }
}
