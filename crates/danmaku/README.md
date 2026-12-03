# danmaku

High-performance, multi-format danmaku (live chat) conversion and SubStation Alpha v4+ (`.ass`) layout engine in pure safe Rust (`#![forbid(unsafe_code)]`).

## Features

- **Multi-format I/O & Merging**:
  - **Inputs**: Bilibili / BililiveRecorder / blrec / `rust-srec` XML (`<d>`, `<sc>`, `<gift>`, `<guard>`, `<toast>`), AcFun/DanmakuFactory JSON, and ASS v4+ reverse parsing, with per-input time shifts and automatic truncated/unclosed `<i>` recovery.
  - **Outputs**: ASS v4+, Bilibili-compatible XML, and RFC 8259 JSON, published atomically via staged sibling files or streamed directly to any `Write` sink.
- **Full Danmaku & Live MsgBox Rendering**:
  - Normal modes (`R2L`, `L2R`, `Top`, `Bottom`), Bilibili-style dampened sublinear scroll-speed curve (`ScrollSpeedMode::BilibiliSmooth`) plus legacy constant survival duration (`ScrollSpeedMode::ConstantDuration`), Mode-7 positioned/animated danmaku, SuperChat 6-tier rounded vector cards with automatic line wrapping, Guard 3-tier membership cards, active Gift combo aggregation, 250 ms push/slide transitions, `\clip` masks, and `--statmode` (`HISTOGRAM` & `TABLE`) vector overlays.
- **High-Throughput Zero-Churn Architecture**:
  - Contiguous `StringArena` (`TextSpan(u32, u32)`) eliminating millions of small string allocations, exposed safely via `Pool`, `DanmakuRef`, and `DanmakuMut`.
  - Dual-path occupancy engine: $O(T)$ discrete uniform-track fast path for standard streams plus $O(\log H)$ iterative segment tree for mixed font sizes.
  - $O(\log W)$ min-heap + hash active sliding window for screen density caps and `REPEAT` deduplication.
  - Pre-validated `Converter` caching single-pass `regex::RegexSet` + 64-bit UID and username hash sets for blacklists.
  - Proportional Unicode grapheme + East Asian Width + ASCII width estimator (plus `WidthMode::LegacyCompat` parity mode).
- **Drop-in `DanmakuFactory` CLI Compatibility (`feature = "cli"`)**:
  - `danmaku::cli::parse_args` and the standalone `danmaku-cli` (`danmaku`) binary accept standard `DanmakuFactory` flags and `DanmakuFactoryConfig.json` files.

## Quick Start

```rust,no_run
use danmaku::{Config, Converter, DensityMode, ScrollSpeedMode};

let config = Config::builder()
    .resolution(1920, 1080)
    .font("Microsoft YaHei", 38)
    .opacity(180)
    .density(DensityMode::NoOverlap)
    .scroll_speed(ScrollSpeedMode::BilibiliSmooth)
    .build()?;

let converter = Converter::new(config)?;
let report = converter.convert_file("input.xml", "output.ass")?;
println!(
    "Converted {} items ({} active, {} msgbox)",
    report.stats.total_parsed, report.stats.active_danmaku, report.stats.msgbox_rendered
);
# Ok::<(), danmaku::Error>(())
```
