//! annotate 管线：OCR 文本 → 带坐标锚点的 Markdown。
//!
//! 这是「坐标 → 文本」方向的业务线（与 `locate` 的「文本 → 坐标」相反）：
//! 把带坐标的 OCR units 对齐到 Markdown，并把坐标标签注入 Markdown。
//!
//! - `markdown`：Markdown 分段解析。
//! - `engine`：迭代式全文对齐（核心编排算法）。
//! - `resolve`：引文解析回源。
//! - `range_ops`：区间运算工具。
//! - `annotate`：坐标注入 / 移除 + Location 编解码。

pub mod annotate;
pub mod engine;
pub mod markdown;
pub mod range_ops;
pub mod resolve;
