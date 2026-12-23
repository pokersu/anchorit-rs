//! Process a PaddleOCR result JSON file: OCR blocks -> anchored text.
//!
//! Usage: cargo run --example process_ocr -- <path/to/ocr.json>
use anchorit_rs::annotate::annotate;
use anchorit_rs::annotate::engine;
use anchorit_rs::model::{Location, TextUnit};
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
        // Normalize bbox per page to 0..1000.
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

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: cargo run --example process_ocr -- <ocr.json>");
    let json = fs::read_to_string(&path).expect("read file");
    let v: Value = serde_json::from_str(&json).expect("parse json");
    let text = v["text"].as_str().unwrap_or("").to_string();

    let units = paddleocr_to_units(&json);
    let spans = engine::align(&text, &units, 0.5, 0.9);
    println!("=== PaddleOCR blocks: {} | aligned: {} ===\n", units.len(), spans.len());

    let annotated = annotate::annotate(&text, &spans);
    let out_path = path.replace(".ocr.json", ".anchored.md");
    fs::write(&out_path, &annotated).expect("write output");
    println!("anchored markdown -> {out_path}\n");

    // Report unaligned blocks.
    let aligned_units: std::collections::HashSet<&TextUnit> = spans.iter().map(|s| &s.unit).collect();
    let unaligned: Vec<&TextUnit> = units.iter().filter(|u| !aligned_units.contains(u)).collect();
    if !unaligned.is_empty() {
        println!("=== unaligned blocks ({}) ===", unaligned.len());
        for u in unaligned {
            let t: String = u.text.chars().take(60).collect();
            println!("  [page {}] {}", u.source_index, t);
        }
    }
}
