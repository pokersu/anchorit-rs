//! Look up a single LLM-extracted value against the OCR JSON and return its bbox.
//!
//! Usage: cargo run --example lookup -- <ocr.json> <query-text>
use anchorit_rs::core::alignment::local_align_unicode;
use anchorit_rs::model::{Location, TextUnit};
use anchorit_rs::core::normalize::{strict, trim};
use serde_json::Value;
use std::fs;

fn paddleocr_to_units(json: &str) -> Vec<TextUnit> {
    let v: Value = serde_json::from_str(json).expect("invalid paddleocr json");
    let mut units = Vec::new();
    for doc in v["documents"].as_array().into_iter().flatten() {
        let meta = &doc["metadata"];
        let page = meta["page_number"].as_i64().unwrap_or(1) - 1;
        let Some(blocks) = meta["blocks"].as_array() else {
            continue;
        };
        let mut max_x = 1.0f64;
        let mut max_y = 1.0f64;
        for b in blocks {
            let bb = &b["bbox"];
            max_x = max_x
                .max(bb["x"].as_f64().unwrap_or(0.0) + bb["width"].as_f64().unwrap_or(0.0));
            max_y = max_y
                .max(bb["y"].as_f64().unwrap_or(0.0) + bb["height"].as_f64().unwrap_or(0.0));
        }
        for b in blocks {
            let text = b["text"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            let bb = &b["bbox"];
            let x = bb["x"].as_f64().unwrap_or(0.0);
            let y = bb["y"].as_f64().unwrap_or(0.0);
            let w = bb["width"].as_f64().unwrap_or(0.0);
            let h = bb["height"].as_f64().unwrap_or(0.0);
            let loc = Location::BBox {
                top: (y / max_y * 1000.0).round() as i32,
                left: (x / max_x * 1000.0).round() as i32,
                bottom: ((y + h) / max_y * 1000.0).round() as i32,
                right: ((x + w) / max_x * 1000.0).round() as i32,
            };
            units.push(TextUnit::new(text, loc, page as i32));
        }
    }
    units
}

fn cp(s: &str) -> Vec<u32> {
    s.chars().map(|c| c as u32).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let query = &args[2];
    let json = fs::read_to_string(path).expect("read file");
    let units = paddleocr_to_units(&json);

    let q = cp(&trim(&strict(query)).text());
    if q.is_empty() {
        println!("（查询归一化后为空）");
        return;
    }

    // For each OCR block, local-align the query inside it; keep the best matches.
    let mut matches: Vec<(&TextUnit, i32)> = Vec::new();
    for unit in &units {
        let t = cp(&trim(&strict(&unit.text)).text());
        if t.is_empty() {
            continue;
        }
        let aln = local_align_unicode(&t, &q, -2, -2);
        if aln.score > 0 {
            matches.push((unit, aln.score));
        }
    }
    matches.sort_by(|a, b| b.1.cmp(&a.1));

    // Full matches first (every query char present); otherwise the top partials.
    let qlen = q.len() as i32;
    let full: Vec<_> = matches.iter().filter(|(_, s)| *s >= qlen).collect();
    let shown: Vec<_> = if !full.is_empty() {
        full
    } else {
        matches.iter().take(3).collect()
    };

    println!("query = {query:?}\n");
    if shown.is_empty() {
        println!("（无匹配）");
        return;
    }
    for (unit, score) in shown {
        println!("score       : {score}");
        println!("OCR 块文本  : {:?}", unit.text);
        println!("bbox (归一化): {:?}", unit.location);
        println!("page        : {}\n", unit.source_index);
    }
}
