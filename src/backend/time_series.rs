//! Time-series backend: timestamped text fragments (audio/video/subtitles/transcripts).

use serde_json::Value;

use crate::model::{Location, TextUnit};

fn to_ms(v: &Value) -> i64 {
    match v {
        Value::Number(n) => (n.as_f64().unwrap_or(0.0) * 1000.0).round() as i64,
        Value::String(s) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

/// Generic timed segments: `[{"text","start","end"}]`, times in seconds.
pub fn from_segments(json: &str) -> Result<Vec<TextUnit>, serde_json::Error> {
    let root: Value = serde_json::from_str(json)?;
    let mut units = Vec::new();
    let mut order = 0;
    if let Some(items) = root.as_array() {
        for item in items {
            let text = item.get("text").and_then(|t| t.as_str()).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let start = item.get("start").map(to_ms).unwrap_or(0);
            let end = item.get("end").map(to_ms).unwrap_or(0);
            units.push(TextUnit::new(text, Location::Time { start_ms: start, end_ms: end }, order));
            order += 1;
        }
    }
    Ok(units)
}

/// Whisper-style STT JSON at segment granularity.
pub fn from_whisper(json: &str) -> Result<Vec<TextUnit>, serde_json::Error> {
    from_whisper_level(json, false)
}

/// Whisper-style STT JSON; `word_level=true` extracts per-word units.
pub fn from_whisper_level(json: &str, word_level: bool) -> Result<Vec<TextUnit>, serde_json::Error> {
    let root: Value = serde_json::from_str(json)?;
    let mut units = Vec::new();
    let mut order = 0;
    if let Some(segments) = root.get("segments").and_then(|s| s.as_array()) {
        for seg in segments {
            if word_level {
                if let Some(words) = seg.get("words").and_then(|w| w.as_array()) {
                    for w in words {
                        let text = w.get("word").and_then(|t| t.as_str()).unwrap_or("");
                        if text.is_empty() {
                            continue;
                        }
                        let start = w.get("start").map(to_ms).unwrap_or(0);
                        let end = w.get("end").map(to_ms).unwrap_or(0);
                        units.push(TextUnit::new(text, Location::Time { start_ms: start, end_ms: end }, order));
                        order += 1;
                    }
                }
            } else {
                let text = seg.get("text").and_then(|t| t.as_str()).unwrap_or("");
                if text.is_empty() {
                    continue;
                }
                let start = seg.get("start").map(to_ms).unwrap_or(0);
                let end = seg.get("end").map(to_ms).unwrap_or(0);
                units.push(TextUnit::new(text, Location::Time { start_ms: start, end_ms: end }, order));
                order += 1;
            }
        }
    }
    Ok(units)
}

fn srt_timestamp_to_ms(ts: &str) -> i64 {
    let ts = ts.trim();
    let hms: Vec<&str> = ts.split(':').collect();
    let h: i64 = hms[0].parse().unwrap_or(0);
    let m: i64 = hms[1].parse().unwrap_or(0);
    let sec_ms: Vec<&str> = hms[2].split(',').collect();
    let s: i64 = sec_ms[0].parse().unwrap_or(0);
    let ms: i64 = sec_ms.get(1).map(|x| x.parse().unwrap_or(0)).unwrap_or(0);
    ((h * 60 + m) * 60 + s) * 1000 + ms
}

/// SubRip (.srt) subtitles: `HH:MM:SS,mmm --> HH:MM:SS,mmm`.
pub fn from_srt(srt: &str) -> Vec<TextUnit> {
    let mut units = Vec::new();
    let mut order = 0;
    for block in srt.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        for i in 0..lines.len() {
            if !lines[i].contains("-->") {
                continue;
            }
            let parts: Vec<&str> = lines[i].split("-->").map(|s| s.trim()).collect();
            if parts.len() < 2 {
                continue;
            }
            let start = srt_timestamp_to_ms(parts[0]);
            let end = srt_timestamp_to_ms(parts[1]);
            let mut text = String::new();
            for line in &lines[i + 1..] {
                let t = line.trim();
                if !t.is_empty() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(t);
                }
            }
            if !text.is_empty() {
                units.push(TextUnit::new(text, Location::Time { start_ms: start, end_ms: end }, order));
                order += 1;
            }
            break;
        }
    }
    units
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_segments_basic() {
        let units = from_segments(r#"[{"text":"hello","start":0.0,"end":1.0},{"text":"world","start":1.0,"end":2.5}]"#).unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].text, "hello");
        assert_eq!(units[0].location, Location::Time { start_ms: 0, end_ms: 1000 });
        assert_eq!(units[1].location, Location::Time { start_ms: 1000, end_ms: 2500 });
    }

    #[test]
    fn from_whisper_segments() {
        let units = from_whisper(r#"{"segments":[{"text":"hello","start":0.0,"end":1.5},{"text":"bye","start":1.5,"end":2.5}]}"#).unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[1].location, Location::Time { start_ms: 1500, end_ms: 2500 });
    }

    #[test]
    fn from_srt_basic() {
        let units = from_srt("1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n2\n00:00:03,500 --> 00:00:05,000\nSecond line");
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].text, "Hello world");
        assert_eq!(units[0].location, Location::Time { start_ms: 1000, end_ms: 3000 });
    }
}
