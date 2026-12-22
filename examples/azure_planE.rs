//! 方案 E：Azure word（含 span）→ 词间空格编码进 text → locate 词级定位。
use anchorit_rs::ffi::{ancorit_locate, ancorit_free};
use anchorit_rs::model::{Location, TextUnit};
use serde_json::Value;
use std::ffi::{c_char, CString};
use std::fs;

fn azure_words_to_units(json: &str) -> Vec<TextUnit> {
    let v: Value = serde_json::from_str(json).unwrap();
    let content: String = v["content"].as_str().unwrap_or("").to_string();
    let content_chars: Vec<char> = content.chars().collect();
    // 收集所有词 (page, offset, length, text, polygon)
    let mut words = Vec::new();
    for page in v["pages"].as_array().into_iter().flatten() {
        let pn = page["pageNumber"].as_i64().unwrap_or(1) as i32 - 1;
        for w in page["words"].as_array().into_iter().flatten() {
            let text = w["content"].as_str().unwrap_or("");
            let span = &w["span"];
            let off = span["offset"].as_i64().unwrap_or(0) as usize;
            let len = span["length"].as_i64().unwrap_or(0) as usize;
            let poly: Vec<f64> = w["polygon"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
            words.push((pn, off, len, text.to_string(), poly));
        }
    }
    words.sort_by_key(|w| (w.0, w.1));

    let mut units = Vec::new();
    for i in 0..words.len() {
        let (pn, off, len, text, poly) = &words[i];
        let mut t = text.clone();
        // 方案 E：算与下一个词的 gap，有空格就加尾随空格
        if i + 1 < words.len() {
            let next_off = words[i+1].1;
            let gap = next_off as i64 - (*off as i64 + *len as i64);
            if gap > 0 {
                let between: String = content_chars[*off + *len .. next_off].iter().collect();
                if between.contains(' ') { t.push(' '); }
            }
        }
        // polygon → bbox
        let xs = [poly[0], poly[2], poly[4], poly[6]];
        let ys = [poly[1], poly[3], poly[5], poly[7]];
        let left = xs.iter().cloned().fold(f64::INFINITY, f64::min);
        let right = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let top = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        let bottom = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        units.push(TextUnit::new(
            t,
            Location::BBox {
                top: (top*100.0).round() as i32,
                left: (left*100.0).round() as i32,
                bottom: (bottom*100.0).round() as i32,
                right: (right*100.0).round() as i32,
            },
            *pn as i32 * 100000 + i as i32,
        ));
    }
    units
}

fn units_to_json(units: &[TextUnit]) -> String {
    let items: Vec<String> = units.iter().map(|u| {
        if let Location::BBox { top, left, bottom, right } = u.location {
            format!(r#"{{"text":"{}","kind":"bbox","top":{},"left":{},"bottom":{},"right":{},"source_index":{}}}"#,
                u.text, top, left, bottom, right, u.source_index)
        } else { String::new() }
    }).collect();
    format!("[{}]", items.join(","))
}

fn locate(units_json: &str, context: &str, value: &str, precise: u8) -> String {
    let u = CString::new(units_json).unwrap();
    let query_json = serde_json::json!({
        "context": context,
        "value": value,
        "precise": precise != 0,
    });
    let q = CString::new(query_json.to_string()).unwrap();
    let p = ancorit_locate(u.as_ptr() as *const c_char, q.as_ptr() as *const c_char);
    if p.is_null() { return "null".into(); }
    let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    ancorit_free(p);
    s
}

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let json = fs::read_to_string(&path).unwrap();
    let units = azure_words_to_units(&json);
    println!("词级 units: {}\n", units.len());
    let units_json = units_to_json(&units);

    let fields = [
        ("姓名", "陈翔", "陈翔"),
        ("城市", "广州市", "现居地:广州市"),
        ("电话", "18665020931", "电话:18665020931"),
        ("公司", "Symbio Systems Inc.(ACME)", "Symbio Systems Inc.(ACME) 法本信息技术股份有限公司"),
    ];
    for (name, value, context) in fields {
        println!("=== {name}: value={value:?} ===");
        println!("  precise: {}", locate(&units_json, context, value, 1));
    }
}
