//! 200 字段 locate 性能基准：ancorit_locate_many（批量）vs ancorit_locate（逐个）。
//!
//! 用法：cargo run --release --example locate_bench
//!
//! 与 anchorit-java 的 MediaReleasePerfTest 使用同一份 fixture 和 200 个字段，
//! 便于同构建模式（release）下对比 Rust 直调与 Java FFM 调用的性能。

use anchorit_rs::ffi::{ancorit_free, ancorit_locate, ancorit_locate_many};
use anchorit_rs::model::{Location, TextUnit};
use serde_json::Value;
use std::ffi::{c_char, CString};
use std::fs;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Azure word → unit 适配器（与 tests/common/mod.rs 一致）
// ---------------------------------------------------------------------------

fn azure_words_to_units(json: &str) -> Vec<TextUnit> {
    let v: Value = serde_json::from_str(json).unwrap();
    let content: String = v["content"].as_str().unwrap_or("").to_string();
    let content_chars: Vec<char> = content.chars().collect();

    let mut words = Vec::new();
    for page in v["pages"].as_array().into_iter().flatten() {
        let pn = page["pageNumber"].as_i64().unwrap_or(1) as i32 - 1;
        for w in page["words"].as_array().into_iter().flatten() {
            let text = w["content"].as_str().unwrap_or("");
            let span = &w["span"];
            let off = span["offset"].as_i64().unwrap_or(0) as usize;
            let len = span["length"].as_i64().unwrap_or(0) as usize;
            let poly: Vec<f64> = w["polygon"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
                .unwrap_or_default();
            words.push((pn, off, len, text.to_string(), poly));
        }
    }
    words.sort_by_key(|w| (w.0, w.1));

    let mut units = Vec::new();
    for i in 0..words.len() {
        let (pn, off, len, text, poly) = &words[i];
        let mut t = text.clone();
        if i + 1 < words.len() {
            let next_off = words[i + 1].1;
            let gap = next_off as i64 - (*off as i64 + *len as i64);
            if gap > 0 {
                let between: String = content_chars[*off + *len..next_off].iter().collect();
                if between.contains(' ') {
                    t.push(' ');
                }
            }
        }
        let xs = [poly[0], poly[2], poly[4], poly[6]];
        let ys = [poly[1], poly[3], poly[5], poly[7]];
        let left = xs.iter().cloned().fold(f64::INFINITY, f64::min);
        let right = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let top = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        let bottom = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        units.push(TextUnit::new(
            t,
            Location::BBox {
                top: (top * 100.0).round() as i32,
                left: (left * 100.0).round() as i32,
                bottom: (bottom * 100.0).round() as i32,
                right: (right * 100.0).round() as i32,
            },
            *pn as i32 * 100000 + i as i32,
        ));
    }
    units
}

fn units_to_json(units: &[TextUnit]) -> String {
    let items: Vec<Value> = units
        .iter()
        .filter_map(|u| match u.location {
            Location::BBox { top, left, bottom, right } => Some(serde_json::json!({
                "text": u.text,
                "kind": "bbox",
                "top": top,
                "left": left,
                "bottom": bottom,
                "right": right,
                "source_index": u.source_index,
            })),
            _ => None,
        })
        .collect();
    serde_json::to_string(&items).unwrap()
}

fn locate(units_json: &str, context: &str, value: &str) -> Vec<Value> {
    let u = CString::new(units_json).unwrap();
    let query_json = serde_json::json!({
        "context": context,
        "value": value,
        "precise": true,
    });
    let q = CString::new(query_json.to_string()).unwrap();
    let p = ancorit_locate(u.as_ptr() as *const c_char, q.as_ptr() as *const c_char);
    if p.is_null() {
        return Vec::new();
    }
    let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    ancorit_free(p);
    serde_json::from_str(&s).unwrap_or_default()
}

fn locate_many(units_json: &str, queries_json: &str) -> Vec<Value> {
    let u = CString::new(units_json).unwrap();
    let q = CString::new(queries_json).unwrap();
    let p = ancorit_locate_many(u.as_ptr() as *const c_char, q.as_ptr() as *const c_char);
    if p.is_null() {
        return Vec::new();
    }
    let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    ancorit_free(p);
    serde_json::from_str(&s).unwrap_or_default()
}

fn main() {
    let base = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    let azure = fs::read_to_string(format!("{base}/media_release_2025_layout_result.json")).unwrap();
    let exs: Value = serde_json::from_str(
        &fs::read_to_string(format!("{base}/media_release_extractions.json")).unwrap(),
    )
    .unwrap();
    let exs = exs["extractions"].as_array().unwrap();
    let n = exs.len();

    let units = azure_words_to_units(&azure);
    let uj = units_to_json(&units);

    let queries: Vec<Value> = exs
        .iter()
        .map(|e| {
            serde_json::json!({
                "context": e["context"].as_str().unwrap(),
                "value": e["value"].as_str().unwrap(),
                "precise": true,
            })
        })
        .collect();
    let qj = serde_json::to_string(&queries).unwrap();

    println!("字段数: {n}");

    // 预热
    locate_many(&uj, &qj);
    for _ in 0..3 {
        locate(&uj, exs[0]["context"].as_str().unwrap(), exs[0]["value"].as_str().unwrap());
    }

    // 批量
    let t0 = Instant::now();
    let batch = locate_many(&uj, &qj);
    let batch_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // 逐个
    let t1 = Instant::now();
    for e in exs {
        locate(&uj, e["context"].as_str().unwrap(), e["value"].as_str().unwrap());
    }
    let loop_ms = t1.elapsed().as_secs_f64() * 1000.0;

    println!("locate_many（批量 1 次）: {batch_ms:.1} ms → {:.3} ms/字段", batch_ms / n as f64);
    println!("locate（逐个 {n} 次）: {loop_ms:.1} ms → {:.3} ms/字段", loop_ms / n as f64);
    println!("批量是逐次的 {:.1} 倍快", loop_ms / batch_ms);

    // 验证批量正确性
    let mut mismatch = 0;
    for (i, e) in exs.iter().enumerate() {
        let got: Vec<i32> = batch[i]["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["source_index"].as_i64().unwrap() as i32)
            .collect();
        let expected: Vec<i32> = e["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap() as i32)
            .collect();
        if got != expected {
            mismatch += 1;
        }
    }
    println!("批量结果 source_index 与 expected 不一致的字段数: {mismatch} / {n}");
}
