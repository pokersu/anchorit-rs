# anchorit-rs

Rust 版「文本 → 位置」锚定引擎，是 Python `anchorite` 0.5.2（见仓库内
`../anchorite` 目录）的方法级 1:1 复刻，与 [anchorit-java](../anchorit-java)
保持行为一致。

它解决的核心问题：**当一份文档经过 OCR、再经过 LLM 改写/提取后，如何把 LLM 产出的
文本片段重新定位回原始文档的坐标**（PDF 像素框、音视频时间戳、表格单元格、树节点、
字符偏移等）。

```
OCR 结果(带 bbox) ──┐
                    ├──▶ LLM 整理/提取 ──▶ 干净文本/字段 ──▶ anchorit-rs 对齐 ──▶ 坐标
源数据(TextUnit) ──┘                                        (normalize + Smith-Waterman)
```

---

## 目录

1. [架构总览](#1-架构总览)
2. [分层与编译 feature](#2-分层与编译-feature)
3. [核心数据模型](#3-核心数据模型)
4. [算法原理](#4-算法原理)
5. [模块详解](#5-模块详解)
6. [FFI 导出层](#6-ffi-导出层)
7. [运行方式](#7-运行方式)
8. [用法示例](#8-用法示例)

---

## 1. 架构总览

```
┌─────────────────────────────────────────────────────────────┐
│                       应用 / Java (FFM)                       │
│   PaddleOcr 适配器 ──▶ NativeAncorit.annotate / locate        │
└───────────────────────────┬─────────────────────────────────┘
                            │ C ABI (ancorit_*)
┌───────────────────────────▼─────────────────────────────────┐
│                      ffi.rs（导出层，backend 无关）            │
│   ancorit_annotate / ancorit_locate / ancorit_locate_many    │
├──────────────────────────────────────────────────────────────┤
│              engine（迭代对齐）  annotate（坐标注入）           │
│              resolve（引用解析）  range_ops（区间运算）          │
├──────────────────────────────────────────────────────────────┤
│   alignment（对齐内核：Gotoh / top-k / kmer）                  │
│   normalize（文本归一化）  model（Location/TextUnit）           │
├──────────────────────────────────────────────────────────────┤
│              backend/*（5 种后端解析器，可选）                  │
└──────────────────────────────────────────────────────────────┘
```

**分层原则**：下层（alignment/normalize/model）是**文本对齐内核**，完全不感知「位置
是什么」；上层（engine/annotate/resolve/ffi）用 `Location` 这个抽象把对齐结果映射到
具体坐标；`backend/*` 只负责「源数据格式 → `TextUnit`」的解析。

---

## 2. 分层与编译 feature

| 层 | 模块 | feature | 说明 |
|---|---|---|---|
| 核心（无条件） | `alignment` `normalize` `model` `markdown` | — | 对齐内核，不依赖任何可选能力 |
| 全文对齐链 | `engine` `annotate` `resolve` `range_ops` | `annotate` | 迭代对齐、坐标注入、引用解析 |
| FFI 导出 | `ffi` | `ffi` | C ABI；`locate` 始终可用，`annotate` 另需 `annotate` |
| 后端解析器 | `backend/*` | `backend` | 5 种数据格式 → `TextUnit` |

```toml
[features]
default = ["annotate", "ffi"]
annotate = ["dep:serde_json"]                 # engine/annotate/resolve/range_ops
ffi = ["dep:serde", "dep:serde_json"]        # FFI 层
backend = ["dep:scraper", "dep:ego-tree", "dep:serde_json"]
```

**编译组合**：

```bash
# 只做字段提取（locate），不编译全文对齐链 —— 最精简
cargo build --no-default-features --features ffi

# 完整功能（默认）
cargo build

# 完整 + 5 种后端解析器
cargo build --features backend
```

设计动机：`ancorit_locate` 只依赖 `alignment + normalize + model` 三个轻量模块；而
`ancorit_annotate` 需要整条 `engine → annotate → resolve` 链。拆分后，只做「LLM 字段
提取 → bbox」的调用方不再被迫编译全文对齐。

---

## 3. 核心数据模型

### Location —— 泛化的「位置」

```rust
pub enum Location {
    Time { start_ms: i64, end_ms: i64 },          // 音频/视频/字幕
    BBox { top: i32, left: i32, bottom: i32, right: i32 }, // PDF/图片 OCR
    Cell { sheet: String, row: i32, col: i32, end_row: i32, end_col: i32 }, // 表格
    Selector(String),                              // 树结构（CSS/XPath）
    Offset { start: usize, end: usize },           // 纯文本字符偏移
}
```

### TextUnit —— 源数据的一「块」

```rust
pub struct TextUnit {
    pub text: String,        // 文本内容
    pub location: Location,  // 它在源里的位置
    pub source_index: i32,   // 阅读顺序（页/段/时间序）
}
```

对齐算法**只读 `text`**，`location` 对它完全透明——这就是「同一套对齐算法通用于五种
backend」的根本原因。

---

## 4. 算法原理

### 4.1 归一化（normalize）

让「LLM 改过的文本」和「OCR 原文」在比较前先落到同一个规范形式：

1. **NFKD 分解**：连字 `ﬁ→fi`、全角 `Ａ→A`、数学符号 `²→2`、重音 `é→e+◌́`
2. **ASCII 小写**：`A→a`（用 `to_ascii_lowercase`，避免 Unicode 多字符折叠）
3. **保留 Unicode 字母数字**：中文「陈翔」、日文、阿拉伯文等全部保留
4. **非字母数字折叠**：`strict` 折成单个空格（保留词边界），`loose` 直接丢弃
5. **combining mark 零宽度**：`é` 归一化成 `e`，不产生多余空格

```
"USD: 1,234,567"  →  "usd 1 234 567"
"陈翔"            →  "陈翔"
```

### 4.2 Smith-Waterman 局部对齐（Gotoh 仿射 gap）

四种对齐策略，核心是 **Gotoh 算法**（gap 开启与延伸分开计分）：

```
gap_cost(len) = gap_open + gap_extend × (len - 1)     // 默认 -2 / -2
```

| 模式 | 语义 | 用途 |
|---|---|---|
| `local` | 两端可自由丢弃（Smith-Waterman） | 在长文本里找短片段 |
| `global` | 两端强制对齐（Needleman-Wunsch） | 等长序列精确对齐 |
| `local_global` | B 全局、A 局部 | OCR 块对齐到 markdown 片段 |
| `overlap` | 首尾重叠对齐 | 拼接、续写检测 |

打分规则（Unicode 路径，方案 A）：

```
match_score(a, b) = a == b ? +1 : -1
```

DP 结构（用两列滚动数组 + 两个 gap 数组，O(n·m) 时间、O(m) 额外空间）：

```
M(i,j)  匹配/替换
E(i,j)  A 中的 gap（B 插入）—— hgap
F(i,j)  B 中的 gap（A 删除）—— vgap
```

回溯通过 `dir` 矩阵记录方向，压缩成 `Fragment`（Match / AGap / BGap）序列。

### 4.3 双路径 Unicode 策略

归一化后按「是否纯 ASCII」分叉：

- **纯 ASCII**：字符编码进 36 字符字母表 `[a-z0-9 ]`，用稠密打分矩阵（1:1 复刻原
  版，最快）
- **含非 ASCII**：改用 Unicode code point + 规则打分（相同 +1 / 不同 -1）

这样英文路径保持与原版逐字节一致，同时中文/日文/阿拉伯文等也能正确对齐。详见
[`docs/unicode-support.md`](docs/unicode-support.md)。

### 4.4 top-k 无 gap 局部对齐

第一轮对齐用「无 gap」版本找高置信度候选，分两种实现：

- **`top_k_ungapped_local_align`**：对角线扫描 + Kadane 求最大子段和
- **`top_k_ungapped_local_align_kmer`**：kmer 滚动哈希先建索引，只扫描有 kmer 命中的
  对角线段（长文档加速）

### 4.5 迭代对齐（engine）

对应 anchorite 的 `align_anchors`，把 OCR 块逐步锚到 markdown：

```
1. 按 <!--page--> 标记切分文档
2. 第一轮：ungapped top-k 找候选
   - uniqueness 过滤：top2 分数 ≥ top1 × 0.5 则拒绝（歧义）
   - min_overlap 过滤：覆盖不足则拒绝
3. 后续轮：gapped local_global 对齐剩余块
4. span 分配：source-order 一致性 + new-coverage（新覆盖 ≥ 90% 才接受）
5. 迭代到收敛（无新分配）
```

---

## 5. 模块详解

| 模块 | 职责 | 关键 API |
|---|---|---|
| `alignment` | 对齐内核 | `local/global/local_global/overlap_align`、`top_k_ungapped_local_align(_kmer)`、`*_unicode`、`encode/decode/make_score_matrix` |
| `normalize` | 归一化 | `strict`、`loose`、`strict_html`、`trim`、`nfkd_alnum`、`strip_spans` |
| `model` | 数据模型 | `Location`、`TextUnit`、`Span`、`Anchor` |
| `engine` | 迭代对齐 | `align(markdown, units, …)`、`align_anchors(markdown, anchors, …)` |
| `annotate` | 坐标注入/移除 | `annotate`、`strip`、`encode_location/parse_location` |
| `resolve` | 引用解析 | `resolve`、`resolve_quote`、`is_quote_grounded`、`locate_quote_span` |
| `range_ops` | 区间运算 | `subtract`、`union`、`intersect`、`contained` |
| `markdown` | markdown 工具 | 分片、页标记 renumber |

### backend（可选 feature）

每种后端只做一件事：把特定数据格式解析成 `TextUnit`（带对应 `Location`）：

| backend | Location | 解析器 |
|---|---|---|
| `visual` | BBox | `from_rects`、`from_google_document_ai`、`make_bbox` |
| `time_series` | Time | `from_segments`、`from_whisper`、`from_whisper_level`、`from_srt` |
| `spreadsheet` | Cell | `from_cells` |
| `tree` | Selector | `from_html`、`from_xml` |
| `plain_text` | Offset | `from_lines`、`from_paragraphs` |

---

## 6. FFI 导出层

C ABI，供 Java（FFM/JNI）或其他语言调用。**backend 无关**：只认通用 units 格式，
OCR 引擎适配器（如 PaddleOCR → units）在调用方实现。

### 输入 units 格式

```json
[
  {"text":"陈翔","kind":"bbox","top":72,"left":58,"bottom":110,"right":137,"source_index":0}
]
```

`kind` 决定 `Location` 变体，其余字段按 kind 填写。

### 四个导出函数

```c
// 全文对齐 + 坐标注入（需 annotate feature）
char* ancorit_annotate(const char* markdown, const char* units_json);

// 单个 context(+value) 定位（value 可选，用于块内字符比例估算）
char* ancorit_locate(const char* units_json, const char* context, const char* value);

// 批量 [{context, value}]
char* ancorit_locate_many(const char* units_json, const char* queries_json);

// 释放上面返回的字符串
void  ancorit_free(char* s);
```

`ancorit_locate` 返回示例（bbox，value 非空时含 value 级子框估算）：

```json
[{"kind":"bbox","source_index":0,"score":3,"text":"现居地：广州市 电话：18665020931",
  "top":120,"left":52,"bottom":165,"right":418,
  "value_top":120,"value_left":119,"value_bottom":165,"value_right":168}]
```

> `value_*` 是按「字符水平均匀分布」估算的子框，**近似值**。要精确到词级，需 OCR
> 提供词级 bbox。

---

## 7. 运行方式

### 构建与测试

```bash
cargo build                          # 默认 annotate + ffi
cargo build --features backend       # 加 5 种后端解析器
cargo test                           # 核心测试
cargo test --features backend        # 全量测试

# 只编 locate 的精简库
cargo build --no-default-features --features ffi
```

### 示例程序（`cargo run --example …`）

| example | 演示内容 |
|---|---|
| `field_extraction` | 5 种 backend 下「value/context → Location」的通用性 |
| `real_extraction` | 真实 PaddleOCR 文件：LLM 字段提取 → bbox |
| `process_ocr` | OCR JSON → 带坐标注释的 markdown |
| `lookup` | 单个字段值 → bbox |
| `cjk_demo` | 中文简历端到端 |
| `debug_align` | 诊断某个块为何被 uniqueness 拒绝 |

```bash
cargo run --example real_extraction -- /path/to/ocr.json
```

### 三平台动态库编译脚本

```bash
./scripts/build-libs.sh            # macOS + Linux(docker) + Windows(mingw)
./scripts/build-libs.sh macos      # 单平台
FEATURES="ffi" ./scripts/build-libs.sh macos   # 自定义 features
```

产物输出到 `libs/`，并同步刷新 `../anchorit-java/libanchorit_rs.dylib`。

---

## 8. 用法示例

### 8.1 Rust API：字段提取 → bbox

```rust
use anchorit_rs::alignment::local_align_unicode;
use anchorit_rs::model::{Location, TextUnit};
use anchorit_rs::normalize::{strict, trim};

fn cps(s: &str) -> Vec<u32> {
    trim(&strict(s)).chars.iter().map(|c| c as u32).collect()
}

fn locate(units: &[TextUnit], context: &str) -> Option<Location> {
    let q = cps(context);
    let mut best: Option<(Location, i32)> = None;
    for u in units {
        let t = cps(&u.text);
        let score = local_align_unicode(&t, &q, -2, -2).score;
        if best.as_ref().map_or(true, |(_, s)| score > *s) {
            best = Some((u.location.clone(), score));
        }
    }
    best.map(|(loc, _)| loc)
}
```

### 8.2 Rust API：全文对齐 + 坐标注入

```rust
use anchorit_rs::{annotate, engine};

// units: OCR 块（TextUnit + BBox）
let spans = engine::align(&markdown, &units, 0.5, 0.9);
let annotated = annotate::annotate(&markdown, &spans);
// -> markdown 中嵌入 <span data-location="bbox:…">
```

### 8.3 Rust API：引用验证（幻觉检测）

```rust
use anchorit_rs::resolve;

assert!(resolve::is_quote_grounded(text, "棕色狐狸跳过"));   // 引用是否在原文
let span = resolve::locate_quote_span(text, "棕色狐狸跳过"); // 引用在哪
```

### 8.4 Java 侧（FFM）

```java
// PaddleOCR JSON -> 通用 units（上层适配器）
String units = PaddleOcr.toUnitsJson(ocrJson);

// 块级 / value 级 / 批量定位
String block = NativeAncorit.locate(units, "广州市");
String value = NativeAncorit.locate(units, "现居地：广州市 电话：18665020931", "广州市");
String batch = NativeAncorit.locateMany(units, "[{\"context\":\"陈翔\",\"value\":\"陈翔\"}]");
```

---

## 目录结构

```
anchorit-rs/
├── src/
│   ├── lib.rs          # 模块声明 + feature gate
│   ├── alignment.rs    # 对齐内核（Gotoh / top-k / kmer / unicode）
│   ├── normalize.rs    # 文本归一化
│   ├── model.rs        # Location / TextUnit / Span / Anchor
│   ├── engine.rs       # 迭代对齐
│   ├── annotate.rs     # 坐标注入 / 移除
│   ├── resolve.rs      # 引用解析
│   ├── range_ops.rs    # 区间运算
│   ├── markdown.rs     # markdown 工具
│   ├── ffi.rs          # C ABI 导出
│   ├── main.rs         # 英文简历演示 bin（需 annotate）
│   └── backend/        # 5 种后端解析器（可选）
├── examples/           # 6 个可运行示例
├── scripts/build-libs.sh  # 三平台编译脚本
├── libs/               # 预编译三平台动态库
└── docs/unicode-support.md
```
