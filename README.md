# anchorit-rs

> **一句话**：这个库能把「LLM 改写/提取出来的文字」定位回「原始文档里的具体坐标」，
> 让你在 PDF、图片、音视频、表格上**高亮** LLM 说的那句话原本在哪。

---

## 目录

- [一、先用大白话搞懂它是干嘛的](#一先用大白话搞懂它是干嘛的)
- [二、一个完整例子（输入是什么、输出是什么）](#二一个完整例子输入是什么输出是什么)
- [三、核心名词表（不懂的词先查这里）](#三核心名词表不懂的词先查这里)
- [四、代码地图（想找某段逻辑去哪看）](#四代码地图想找某段逻辑去哪看)
- [五、数据是怎么流动的](#五数据是怎么流动的)
- [六、算法原理（从直觉到细节）](#六算法原理从直觉到细节)
- [七、从零开始跑起来](#七从零开始跑起来)
- [八、API 速查表](#八api-速查表)
- [九、目录结构](#九目录结构)

---

## 一、先用大白话搞懂它是干嘛的

### 问题背景

想象你要处理一份扫描的 PDF（比如一份合同、一张简历）：

1. **OCR**（光学字符识别）把图片里的文字抠出来，顺便告诉你每个字/每行在页面上的
   **坐标**（`bbox`，包围盒，就是"这段文字在页面的哪个矩形区域"）。
2. 你把文字喂给 **LLM**（大语言模型），让它整理、提取、改写——比如从简历里提取
   "姓名、电话、工作经历"。
3. 现在你想在 UI 上**高亮** LLM 提取出的"电话"在 PDF 里的位置。

**问题来了**：LLM 经常改写文字（`Java开发工程师` 被写成 `Java Engineer`、删掉标点、
合并句子）。文字一变，OCR 给你的坐标就对不上了——你没法直接查"这个改写后的词原来
在哪"。

**这个库解决的就是这件事**：它靠「文本对齐」的算法，把 LLM 产出的文字**重新找回到
原始文档的坐标**上。

### 一个类比

把原始文档想成一本**带页码的书**：

- OCR = 给书里每个词都标了页码（精确到行、列）。
- LLM = 把书**重新抄写/改写**成了一份新稿子（改措辞、删废话、合并段落）。
- 这个库 = 一个"校对员"，它拿着 LLM 的新稿子，找出新稿子里每一句**原本对应原书的
  哪一页哪一行**。

有了这个对应关系，UI 才能把新稿子上的话，高亮回原书的对应位置。

---

## 二、一个完整例子（输入是什么、输出是什么）

这是最直观的理解方式。假设一份简历 OCR 后得到这些「文本块 + 坐标」：

```json
[
  {"text": "张三",              "bbox": {"x":58, "y":72,  "width":79,  "height":38}},
  {"text": "现居地：广州市 电话：13800138000", "bbox": {"x":52, "y":120, "width":366, "height":45}}
]
```

LLM 从这份简历里提取出了字段，其中一个是：

```json
{"value": "13800138000", "context": "现居地：广州市 电话：13800138000"}
```

- `value`：LLM 认为的「电话」这个字段的值
- `context`：LLM 引用的一句原文（用来消歧，因为文档里可能有很多重复的词）

**这个库做的事**：拿着 `context` 去上面那些文本块里「对齐」，找到匹配的那一块，
把它的坐标返回：

```json
{"top":120, "left":52, "bottom":165, "right":418, "score":3,
 "text": "现居地：广州市 电话：13800138000"}
```

于是 UI 就可以在 PDF 的 `(52,120)` 到 `(418,165)` 这个矩形上画高亮框。

**关键点**：LLM 只负责输出文字，坐标是这个库用**确定性的对齐算法**算出来的——
不是让 LLM 猜坐标（LLM 猜坐标会出错、会幻觉）。

---

## 三、核心名词表（不懂的词先查这里）

| 名词 | 大白话解释 | 代码位置 |
|---|---|---|
| **OCR** | 光学字符识别：从图片/PDF 里提取文字 + 位置 | 本项目不做 OCR，只处理 OCR 的结果 |
| **bbox** | bounding box 包围盒：文字在页面上的矩形坐标 `(x, y, width, height)` 或 `(top, left, bottom, right)` | `src/model.rs` 的 `Location::BBox` |
| **Location** | 泛化的「位置」：不一定是像素框，还可能是时间戳、单元格、树节点、字符偏移 | `src/model.rs:26` |
| **TextUnit** | 一段文本 + 它的位置 + 阅读顺序，是「源数据」的最小单位 | `src/model.rs:64` |
| **归一化 (normalize)** | 把文字「洗干净」再比较：去掉标点、统一大小写、全角转半角，让 `USD:1,234` 和 `usd 1 234` 能对上 | `src/normalize.rs` |
| **对齐 (align)** | 找出「两段文字哪里对应」的算法 | `src/alignment.rs` |
| **anchor / 锚点** | 带坐标的文本块，被「锚」到目标文本上的意思 | `src/model.rs` 的 `Anchor` |
| **Smith-Waterman** | 一种经典的「局部对齐」算法，能在长文本里找短片段的最佳匹配 | `src/alignment.rs` 的 `align_generic` |
| **Gotoh** | Smith-Waterman 的改进版，能更精细地处理「缺几个字」的情况 | 同上 |
| **双路径** | 纯英文走一条快速路，含中文等走另一条路，保证都能对齐 | `src/alignment.rs` 的 `*_unicode` 函数 |

---

## 四、代码地图（想找某段逻辑去哪看）

> 行号是「约数」，代码改动后可能漂移；**函数名是稳定的**，用编辑器搜函数名最可靠。

### 4.1 源文件总览（每个文件一句话）

| 文件 | 干什么的 | 何时改它 |
|---|---|---|
| `src/model.rs` | 数据模型：`Location`、`TextUnit`、`Span`、`Anchor` | 想加一种新的「位置」类型 |
| `src/normalize.rs` | 文本归一化 | 想让某些字符比较时被忽略/保留 |
| `src/alignment.rs` | 对齐算法内核（最核心） | 想改对齐的打分、gap、策略 |
| `src/engine.rs` | 迭代对齐：把 OCR 块锚到整篇 markdown | 想改全文对齐流程 |
| `src/annotate.rs` | 坐标注入/移除：在 markdown 里插入 `<span data-location>` | 想改输出格式 |
| `src/resolve.rs` | 引用解析：验证/定位一段 quote | 想做「LLM 幻觉检测」 |
| `src/range_ops.rs` | 区间运算（合并、相减、求交） | 一般不用动 |
| `src/markdown.rs` | markdown 工具（分片、页标记） | 想改文档切分方式 |
| `src/ffi.rs` | C ABI 导出：给 Java 等语言调用 | 想加/改对外接口 |
| `src/backend/` | 5 种数据格式的解析器（OCR/音视频/表格/树/纯文本） | 想支持新的源数据格式 |

### 4.2 核心功能 → 精确位置

**① 「对齐」到底在哪实现？**

- 所有对齐策略的入口：`src/alignment.rs`
  - `local_align`（第 168 行附近）—— 局部对齐，最常用
  - `global_align`、`local_global_align`、`overlap_align` —— 另三种策略
- 真正的算法核心（DP 递推）：`align_generic<T>`（第 982 行附近）—— 泛型版，
  同时服务「英文 byte 路径」和「Unicode 路径」
- 回溯（把分数矩阵翻译成"哪里匹配、哪里缺字"）：`traceback`（第 459 行附近）
- 打分统计：`compute_stats` / `compute_stats_generic`

**② 「归一化」在哪？**

- `src/normalize.rs`
  - `nfkd_alnum`（第 77 行）—— 单个字符的 NFKD 分解 + 过滤
  - `strict`（第 115 行）—— 整段文本归一化（标点折成空格）
  - `loose`（第 161 行）—— 标点直接丢弃
  - `trim`（第 199 行）—— 去掉首尾空格

**③ 「全文对齐」（把整篇 OCR 锚到 markdown）在哪？**

- `src/engine.rs`
  - `align_core`（第 467 行）—— 总入口，迭代循环
  - `compute_candidate_alignments`（第 208 行）—— 算每个块的候选匹配
  - `assign_high_confidence_spans`（第 244 行）—— 第一轮高置信度筛选
  - `assign_spans`（第 338 行）—— 具体分配 + 顺序一致性
  - `process_iteration`（第 411 行）—— 单轮迭代

**④ 「对外接口」（给 Java 调）在哪？**

- `src/ffi.rs`，4 个 `pub extern "C" fn`：
  - `ancorit_annotate`（第 125 行）—— 全文对齐 + 坐标注入
  - `ancorit_locate`（第 326 行）—— 单个 context/value 定位
  - `ancorit_locate_many`（第 368 行）—— 批量定位
  - `ancorit_free`（第 142 行）—— 释放内存

**⑤ 「数据模型」（Location 长什么样）在哪？**

- `src/model.rs`
  - `Location` 枚举（第 26 行）—— 5 种位置类型
  - `TextUnit`（第 64 行）—— 文本 + 位置
  - `Anchor`（第 82 行）—— 带多个 bbox 的锚点

**⑥ 「引用解析」（验证 LLM 说的对不对）在哪？**

- `src/resolve.rs`
  - `is_quote_grounded`（第 223 行）—— 某句引用是否真的在原文里（幻觉检测）
  - `locate_quote_span`（第 263 行）—— 引用在原文的哪段
  - `resolve_quote`（第 311 行）—— 引用对应哪些 bbox

---

## 五、数据是怎么流动的

以「LLM 提取字段 → 定位 bbox」为例，追踪一次完整调用：

```
① 源数据准备（上层/调用方）
   OCR JSON ──解析──▶ Vec<TextUnit>（每个含 text + bbox）
                        │
② 进入 FFI（src/ffi.rs: ancorit_locate）
   解析 units JSON ──▶ Vec<TextUnit>
                        │
③ 预归一化（prepare_units）
   每个 unit 的 text ──normalize──▶ Vec<u32>（code point 序列，缓存复用）
                        │
④ 定位（locate_one）
   对每个 unit：
     context 归一化 ──▶ local_align(unit.cps, context.cps)  ← Smith-Waterman
        ├─ 分数不够 → 跳过这个 unit
        └─ 分数够   → 记录这个 unit 的 Location + score
                        │
⑤ 排序 + 过滤
   按 score 降序；保留「完整匹配」或最佳
                        │
⑥ 序列化返回
   Vec<LocatedUnit> ──serde_json──▶ JSON 字符串 ──CString──▶ 返回给 Java
```

**核心就三步**：归一化 → 对齐 → 拿匹配到的 Location。中间的 `Location` 是什么类型
（bbox/时间/单元格）对齐算法完全不关心，它只看文本。

---

## 六、算法原理（从直觉到细节）

### 6.1 归一化：为什么 `USD:1,234` 能对上 `usd 1 234`

比较两段文字前，先把它们「洗干净」，规则（`src/normalize.rs` 的 `nfkd_alnum`）：

1. **NFKD 分解**：把「长得像但编码不同」的字符统一。连字 `ﬁ` → `fi`，全角 `Ａ` → `A`，
   上标 `²` → `2`，重音 `é` → `e` + 组合符。
2. **统一小写**：`A` → `a`。
3. **保留字母和数字**：中文「张三」、日文、阿拉伯文都保留（这是支持多语言的关键）。
4. **标点处理**：`strict` 模式把标点折成一个空格，`loose` 模式直接丢掉。
5. **组合符零宽**：`é` 分解出的那个「上撇」不占位置，直接忽略。

结果：`"USD: 1,234,567"` 和 `"usd 1 234 567"` 归一化后是一样的，所以能对齐上。

### 6.2 Smith-Waterman：怎么在长文本里找短片段

**直觉**：给两个字符串各画一条线，逐字符比对，相同加分、不同扣分、跳过扣分，然后
找出「总分最高的那段连续对应」。

**动态规划递推**（`align_generic`，第 982 行附近）：

```
分数规则：相同字符 +1，不同 -1
跳过字符（gap）：开启扣 gap_open，每多跳一个再扣 gap_extend
```

核心是填一张 `(目标长 × 查询短)` 的表格，每个格子 = 「走到这里的最佳分数」。四种
策略的区别只在边界条件：

| 模式 | 边界条件 | 适合场景 |
|---|---|---|
| `local` | 两端自由（分数负了就归零重来） | 长文本里找短片段 |
| `global` | 两端强制对齐到底 | 等长序列精确比对 |
| `local_global` | 查询端强制、目标端自由 | OCR 块锚到 markdown |
| `overlap` | 允许首尾重叠 | 拼接/续写检测 |

**空间优化**：不存整张表，只存「当前列 + 上一列」（`prev`/`curr`），内存 O(短串长度)。

### 6.3 双路径：为什么中文也能对齐

归一化后判断文本是「纯 ASCII」还是「含非 ASCII」：

- **纯英文**：字符编码进 36 字符字母表 `[a-z0-9 ]`，用预计算的打分矩阵——快，且与原
  版 anchorite 逐字节一致（`local_align` 等 byte 版函数）。
- **含中文等**：改用 Unicode code point，规则打分「相同 +1 / 不同 -1」
  （`local_align_unicode` 等 `*_unicode` 函数）。

这就是为什么同一套逻辑，英文简历和中文简历都能对齐。详见
[`docs/unicode-support.md`](docs/unicode-support.md)。

### 6.4 top-k 无 gap 对齐：第一轮快速找候选

全文对齐的第一轮先用「不允许跳字符」的简化版（`top_k_ungapped_local_align`，第 751
行附近），沿对角线扫描 + Kadane 求最大子段和，快速找出每个块的前 k 个最佳连续匹配。
长文档可以用 kmer 版本（`top_k_ungapped_local_align_kmer`，第 875 行附近），先给短
片段建哈希索引，跳过不可能命中的对角线。

### 6.5 迭代对齐：为什么不是一把梭

`engine.rs` 的 `align_core` 是「多轮收敛」：

```
第 1 轮：无 gap 快速找「高置信度」匹配
         └─ uniqueness 过滤：第 2 名分数 ≥ 第 1 名 × 0.5 → 拒绝（有歧义）
         └─ min_overlap 过滤：覆盖不足 → 拒绝
第 2+ 轮：用允许 gap 的对齐处理剩下的块
         └─ 顺序一致性：块的先后顺序必须与原文一致
         └─ new-coverage：新覆盖 ≥ 90% 才接受
循环直到没有新的分配
```

为什么要分轮：第一轮「严格快速」先锁定那些独一无二、完全匹配的块；剩下的（重复的、
有改写的）再用更慢但更宽容的算法处理，兼顾速度与召回。

---

## 七、从零开始跑起来

### 7.1 环境要求

- Rust 工具链（`cargo`、`rustc`，edition 2024）
- （可选）Java 21 + Maven，用于 FFI 调用示例
- （可选）Docker + mingw，用于交叉编译 Linux/Windows 库

### 7.2 构建与测试

```bash
cd anchorit-rs

cargo build                # 默认编译（annotate + ffi 全功能）
cargo test                 # 跑单元测试（60 个）
cargo test --features backend   # 含后端解析器（71 个）

# 只编「字段提取」的精简版（不编全文对齐链）
cargo build --no-default-features --features ffi
```

### 7.3 跑示例（最快的上手方式）

```bash
# 1. 字段提取：5 种位置类型都演示一遍
cargo run --example field_extraction

# 2. 真实 OCR 文件：LLM 字段提取 → bbox（需准备一个 OCR JSON）
cargo run --example real_extraction -- /path/to/ocr.json

# 3. 单个字段值 → bbox
cargo run --example lookup -- /path/to/ocr.json 广州市

# 4. 中文简历端到端
cargo run --example cjk_demo
```

> 没有 OCR 文件也能跑 `field_extraction`——它用的是内置的示例数据。

### 7.4 编译三平台动态库（给 Java 用）

```bash
./scripts/build-libs.sh            # macOS + Linux(docker) + Windows(mingw)
./scripts/build-libs.sh macos      # 只编 macOS
```

产物在 `libs/`，并自动刷新 `../anchorit-java/libanchorit_rs.dylib`。

---

## 八、API 速查表

### 8.1 Rust 内部 API

**对齐**（`src/alignment.rs`）：

```rust
use anchorit_rs::alignment::*;

local_align(&a, &b, matrix, gap_open, gap_extend)       // 局部
global_align(&a, &b, matrix, gap_open, gap_extend)      // 全局
local_global_align(&a, &b, matrix, gap_open, gap_extend) // 半全局
top_k_ungapped_local_align(&a, &b, matrix, k, fa, fb)    // 前 k 个无 gap 匹配
local_align_unicode(&a, &b, gap_open, gap_extend)        // Unicode 局部
```

**归一化**（`src/normalize.rs`）：

```rust
strict("Hello, World!")   // → NormalizedText（标点折成空格）
loose("Hello, World!")    // → NormalizedText（标点丢弃）
trim(&nt)                 // → 去首尾空格
```

**全文对齐**（`src/engine.rs`）：

```rust
engine::align(&markdown, &units, uniqueness_threshold, min_overlap) // → Vec<AlignedSpan>
```

**引用解析**（`src/resolve.rs`）：

```rust
resolve::is_quote_grounded(text, quote)       // 引用是否真实（幻觉检测）
resolve::locate_quote_span(text, quote)       // 引用在哪段
resolve::resolve_quote(markdown, spans, quote) // 引用对应哪些 bbox
```

### 8.2 FFI 对外 API（给 Java 等语言）

```c
char* ancorit_annotate(const char* markdown, const char* units_json);
char* ancorit_locate(const char* units_json, const char* context, const char* value);
char* ancorit_locate_many(const char* units_json, const char* queries_json);
void  ancorit_free(char* s);
```

units 格式（backend 无关，OCR 适配器在调用方）：

```json
[{"text":"张三","kind":"bbox","top":72,"left":58,"bottom":110,"right":137,"source_index":0}]
```

---

## 九、目录结构

```
anchorit-rs/
├── src/
│   ├── lib.rs          # 模块声明 + feature gate（想加/拆模块改这里）
│   ├── model.rs        # 数据模型：Location/TextUnit/Span/Anchor
│   ├── normalize.rs    # 文本归一化
│   ├── alignment.rs    # 对齐内核（最核心）
│   ├── engine.rs       # 迭代对齐
│   ├── annotate.rs     # 坐标注入/移除
│   ├── resolve.rs      # 引用解析
│   ├── range_ops.rs    # 区间运算
│   ├── markdown.rs     # markdown 工具
│   ├── ffi.rs          # C ABI 导出
│   ├── main.rs         # 英文简历演示 bin（需 annotate feature）
│   └── backend/        # 5 种后端解析器（可选 feature）
├── examples/           # 6 个可运行示例（上手看这里）
├── scripts/build-libs.sh  # 三平台编译脚本
├── libs/               # 预编译三平台动态库
├── docs/unicode-support.md # 多语言支持方案
└── Cargo.toml          # 依赖 + feature 定义
```

---

## 附：feature 一览（控制编译哪些部分）

| feature | 编译什么 | 适用场景 |
|---|---|---|
| （默认）`annotate` + `ffi` | 全功能 | 完整使用 |
| 只 `ffi` | 核心 + FFI 的 locate | 只做字段提取 |
| `backend` | 加 5 种后端解析器 | 要处理音视频/表格/树等 |
| 全部关闭 | 只核心对齐算法 | 当纯算法库用 |

```bash
cargo build --no-default-features --features ffi      # 只 locate
cargo build --no-default-features --features backend  # 只算法 + 后端
```
