//! Diagnostic: print top-2 ungapped HSPs for representative anchors.
use anchorit_rs::core::alignment::top_k_ungapped_local_align_unicode;
use anchorit_rs::core::normalize::{strict, trim};
use serde_json::Value;
use std::fs;

fn cp(s: &str) -> Vec<u32> {
    s.chars().map(|c| c as u32).collect()
}

fn main() {
    let path = std::env::args().nth(1).unwrap();
    let json = fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&json).unwrap();
    let text = v["text"].as_str().unwrap_or("").to_string();
    let text_cp = cp(&trim(&strict(&text)).text());

    for anchor in [
        "工作经历",
        "工作描述：",
        "稳定性.",
        "法本信息技术股份有限公司 工作描述：",
    ] {
        let a_cp = cp(&trim(&strict(anchor)).text());
        let alns = top_k_ungapped_local_align_unicode(&text_cp, &a_cp, 2, false, false);
        println!("anchor={anchor:?} (归一化后 {} 字)", a_cp.len());
        for (i, aln) in alns.iter().enumerate() {
            let start = aln.a_start();
            let len = aln.fragments[0].len;
            let matched: String = text_cp[start as usize..(start + len) as usize]
                .iter()
                .map(|&c| char::from_u32(c).unwrap())
                .collect();
            println!(
                "  top{}: score={}, 匹配到文本片段={matched:?}",
                i + 1,
                aln.score
            );
        }
        let rejected = alns.len() >= 2 && alns[1].score as f64 >= alns[0].score as f64 * 0.5;
        println!("  => uniqueness 拒绝? {rejected} (top2 >= top1*0.5)\n");
    }
}
