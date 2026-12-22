//! Azure Document Intelligence layout JSON → 词级 units → locate 定位测试。
//! 用法: cargo run --example azure_test -- <layout_result.json>
use anchorit_rs::ffi::{ancorit_locate, ancorit_free};
use anchorit_rs::model::{Location, TextUnit};
use serde_json::Value;
use std::ffi::{c_char, CString};
use std::fs;

/// 解析 Azure layout JSON 的词级 units（每个 word = TextUnit）。
/// polygon 是 inch 坐标 [x1,y1,x2,y2,x3,y3,x4,y4]，转成 top/left/bottom/right，
/// 统一乘以 100 便于阅读。
fn azure_words_to_units(json: &str) -> Vec<TextUnit> {
    let v: Value = serde_json::from_str(json).expect("invalid azure json");
    let mut units = Vec::new();
    let mut order = 0;
    for page in v["pages"].as_array().into_iter().flatten() {
        let page_num = page["pageNumber"].as_i64().unwrap_or(1) as i32 - 1;
        for word in page["words"].as_array().into_iter().flatten() {
            let text = word["content"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            let poly: Vec<f64> = word["polygon"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_f64()).collect())
                .unwrap_or_default();
            if poly.len() < 8 {
                continue;
            }
            let xs = [poly[0], poly[2], poly[4], poly[6]];
            let ys = [poly[1], poly[3], poly[5], poly[7]];
            let left = xs.iter().cloned().fold(f64::INFINITY, f64::min);
            let right = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let top = ys.iter().cloned().fold(f64::INFINITY, f64::min);
            let bottom = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            units.push(TextUnit::new(
                text,
                Location::BBox {
                    top: (top * 100.0).round() as i32,
                    left: (left * 100.0).round() as i32,
                    bottom: (bottom * 100.0).round() as i32,
                    right: (right * 100.0).round() as i32,
                },
                page_num * 10000 + order, // 保持全局阅读顺序
            ));
            order += 1;
        }
    }
    units
}

fn units_to_json(units: &[TextUnit]) -> String {
    let items: Vec<String> = units
        .iter()
        .map(|u| {
            if let Location::BBox { top, left, bottom, right } = u.location {
                format!(
                    r#"{{"text":"{}","kind":"bbox","top":{},"left":{},"bottom":{},"right":{},"source_index":{}}}"#,
                    u.text, top, left, bottom, right, u.source_index
                )
            } else {
                String::new()
            }
        })
        .collect();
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
    if p.is_null() {
        return "null".into();
    }
    let s = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
    ancorit_free(p);
    s
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: azure_test <layout.json>");
    let json = fs::read_to_string(&path).unwrap();
    let units = azure_words_to_units(&json);
    println!("词级 units 总数: {}\n", units.len());
    let units_json = units_to_json(&units);

    // 模拟 LLM 提取的字段（value + context 都从 OCR content 里取 verbatim）
    let fields = [
        ("姓名", "陈翔", "陈翔"),
        ("电话", "18665020931", "电话:18665020931"),
        ("城市", "广州市", "现居地:广州市"),
        ("公司", "Symbio Systems Inc.(ACME)", "Symbio Systems Inc.(ACME) 法本信息技术股份有限公司"),
    ];

    for (name, value, context) in fields {
        println!("=== 字段: {name} ===");
        println!("  value 精确定位(precise=1): {}", locate(&units_json, context, value, 1));
        println!("  context 块级(precise=0):   {}", locate(&units_json, context, value, 0));
        println!();
    }
}
