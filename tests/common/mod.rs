//! 集成测试共享：Azure Document Intelligence word → unit 适配器 + FFI locate 调用。
//!
//! 供 `azure_locate.rs` 与 `media_release_locate.rs` 复用。适配器把 Azure 的
//! `pages[].words[]`（含 `content`/`span`/`polygon`）转成 anchorit 的
//! `TextUnit`，再把它们序列化为 FFI 层接受的 wire JSON。

use anchorit_rs::ffi::{ancorit_free, ancorit_locate};
use anchorit_rs::model::{Location, TextUnit};
use serde_json::Value;
use std::ffi::{c_char, CString};

/// Azure word → unit 适配器（方案 E：词间空格如实编码进 text）。
pub fn azure_words_to_units(json: &str) -> Vec<TextUnit> {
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
        // 方案 E：若与下一词之间有空格，把尾随空格放进本词 text。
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

/// 把 units 序列化为 FFI wire JSON（`serde_json` 负责转义，text 含引号也安全）。
pub fn units_to_json(units: &[TextUnit]) -> String {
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

/// 调用 `ancorit_locate`，返回解析后的完整结果项数组（测试上下文，解析失败即 panic）。
pub fn locate_items(units_json: &str, context: &str, value: &str, precise: u8) -> Vec<Value> {
    locate_items_with_fallback(units_json, context, value, precise, 1)
}

/// 同 [`locate_items`]，可显式指定 `fallback_to_context`。
pub fn locate_items_with_fallback(
    units_json: &str,
    context: &str,
    value: &str,
    precise: u8,
    fallback_to_context: u8,
) -> Vec<Value> {
    let u = CString::new(units_json).unwrap();
    let query_json = serde_json::json!({
        "context": context,
        "value": value,
        "precise": precise != 0,
        "fallback_to_context": fallback_to_context != 0,
    });
    let q = CString::new(query_json.to_string()).unwrap();
    let p = ancorit_locate(
        u.as_ptr() as *const c_char,
        q.as_ptr() as *const c_char,
    );
    assert!(!p.is_null(), "ancorit_locate 返回 null");
    let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    ancorit_free(p);

    let arr: Value = serde_json::from_str(&s).expect("locate 结果不是合法 JSON");
    arr.as_array().unwrap().to_vec()
}
