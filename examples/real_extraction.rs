//! Real OCR file: LLM field extraction -> bbox, against a PaddleOCR result.
//!
//! Usage: cargo run --example real_extraction -- <ocr.json>
//!
//! Simulates an LLM that extracts fields with a verbatim context, then anchors
//! each field back to its bbox using the backend-agnostic `locate` kernel.

use anchorit_rs::core::alignment::local_align_unicode;
use anchorit_rs::model::{Location, TextUnit};
use anchorit_rs::core::normalize::{strict, trim};
use serde_json::Value;
use std::fs;

/// Parse a PaddleOCR result JSON into TextUnits with pixel-space BBox locations.
fn parse_ocr(json: &str) -> Vec<TextUnit> {
    let v: Value = serde_json::from_str(json).expect("invalid OCR JSON");
    let mut units = Vec::new();
    for doc in v["documents"].as_array().into_iter().flatten() {
        let page = doc["metadata"]["page_number"].as_i64().unwrap_or(1) as i32 - 1;
        for b in doc["metadata"]["blocks"].as_array().into_iter().flatten() {
            let text = b["text"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                continue;
            }
            let bb = &b["bbox"];
            let x = bb["x"].as_f64().unwrap_or(0.0);
            let y = bb["y"].as_f64().unwrap_or(0.0);
            let w = bb["width"].as_f64().unwrap_or(0.0);
            let h = bb["height"].as_f64().unwrap_or(0.0);
            units.push(TextUnit::new(
                text,
                Location::BBox {
                    top: y.round() as i32,
                    left: x.round() as i32,
                    bottom: (y + h).round() as i32,
                    right: (x + w).round() as i32,
                },
                page,
            ));
        }
    }
    units
}

fn cps(text: &str) -> Vec<u32> {
    trim(&strict(text)).chars.iter().map(|&c| c as u32).collect()
}

/// Best-matching unit for `context`, returning its Location + score.
fn locate(units: &[TextUnit], context: &str) -> Option<(Location, i32, String)> {
    let q = cps(context);
    let mut best: Option<(Location, i32, String)> = None;
    for unit in units {
        let t = cps(&unit.text);
        if t.is_empty() || q.is_empty() {
            continue;
        }
        let score = local_align_unicode(&t, &q, -2, -2).score;
        if best.as_ref().map_or(true, |(_, s, _)| score > *s) {
            best = Some((unit.location.clone(), score, unit.text.clone()));
        }
    }
    best
}

struct Field {
    name: &'static str,
    value: &'static str,
    context: &'static str,
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: cargo run --example real_extraction -- <ocr.json>");
    let json = fs::read_to_string(&path).expect("read file");
    let units = parse_ocr(&json);
    println!("OCR blocks: {}\n", units.len());

    // Simulated LLM extraction: field, value, verbatim context.
    let fields = vec![
        Field { name: "姓名", value: "张三", context: "张三" },
        Field {
            name: "城市",
            value: "广州市",
            context: "现居地：广州市 电话：13800138000",
        },
        Field {
            name: "电话",
            value: "13800138000",
            context: "现居地：广州市 电话：13800138000 年龄：33",
        },
        Field {
            name: "邮箱",
            value: "example@example.com",
            context: "邮箱：example@example.com",
        },
        Field {
            name: "公司",
            value: "Symbio Systems Inc.(ACME)",
            context: "2021/4-至今 Symbio Systems Inc.(ACME) 工作岗位：Java开发工程师",
        },
        Field {
            name: "学历",
            value: "华南师范大学",
            context: "2019-2023 华南师范大学 专业：计算机科学与技术",
        },
    ];

    let mut hit = 0;
    for f in &fields {
        match locate(&units, f.context) {
            Some((Location::BBox { top, left, bottom, right }, score, matched)) => {
                hit += 1;
                println!("✓ {:<4} = {:?}", f.name, f.value);
                println!("    bbox(top,left,bottom,right) = ({}, {}, {}, {})  score={}", top, left, bottom, right, score);
                println!("    匹配块: {:?}", truncate(&matched, 40));
            }
            Some((other, score, matched)) => {
                hit += 1;
                println!("✓ {:<4} = {:?} -> {:?} (score={}, {})", f.name, f.value, other, score, truncate(&matched, 30));
            }
            None => println!("✗ {:<4} = {:?} -> 未定位", f.name, f.value),
        }
    }
    println!("\n命中 {hit}/{}", fields.len());
}

fn truncate(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        out.push('…');
    }
    out
}
