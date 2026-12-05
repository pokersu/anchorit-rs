//! Core data model: generalized Location, TextUnit, and anchorite-compatible types.

/// A half-open `[start, end)` byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// A generalized position in a source, covering five structural dimensions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    /// Time range (audio/video/subtitles), milliseconds.
    Time { start_ms: i64, end_ms: i64 },
    /// Visual bounding box (PDF/TIFF/image OCR), 0-1000 normalized.
    BBox {
        top: i32,
        left: i32,
        bottom: i32,
        right: i32,
    },
    /// Spreadsheet cell / range, 0-indexed half-open rows/cols.
    Cell {
        sheet: String,
        row: i32,
        col: i32,
        end_row: i32,
        end_col: i32,
    },
    /// Tree-structure node path (CSS selector / XPath).
    Selector(String),
    /// Plain-text character offset range.
    Offset { start: usize, end: usize },
}

impl Location {
    pub fn kind(&self) -> &'static str {
        match self {
            Location::Time { .. } => "time",
            Location::BBox { .. } => "bbox",
            Location::Cell { .. } => "cell",
            Location::Selector(_) => "selector",
            Location::Offset { .. } => "offset",
        }
    }
}

/// A text fragment from a source, paired with its location and reading order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextUnit {
    pub text: String,
    pub location: Location,
    pub source_index: i32,
}

impl TextUnit {
    pub fn new(text: impl Into<String>, location: Location, source_index: i32) -> Self {
        TextUnit {
            text: text.into(),
            location,
            source_index,
        }
    }
}

/// anchorite-compatible `Anchor`: text + page + bounding boxes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub text: String,
    pub page: i32,
    pub boxes: Vec<Location>,
}

/// anchorite-compatible `SpanAnchor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanAnchor {
    pub span: Span,
    pub page: i32,
    pub box_: Location,
}

/// anchorite-compatible `StrippedMarkdown`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrippedMarkdown {
    pub plain_text: String,
    pub validation_map: Vec<ValidationSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationSpan {
    pub start: usize,
    pub end: usize,
    pub location: Location,
}

/// anchorite-compatible `MarkdownSegment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownSegment {
    pub text: String,
    pub page: Option<i32>,
    pub md_start: usize,
    pub md_end: usize,
}
