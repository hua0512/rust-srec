# Danmaku CLI

A standalone, high-performance command-line danmaku converter compatible with `DanmakuFactory`, built on the [`danmaku`](../crates/danmaku/README.md) library crate as part of the [rust-srec](https://github.com/hua0512/rust-srec) workspace.

## Features

- **Multi-format conversion and merging**: read and write Bilibili/BililiveRecorder/blrec/`rust-srec` XML, AcFun/DanmakuFactory JSON, and ASS v4+ subtitles, with per-input time shifts and recovery for truncated XML files.
- **`DanmakuFactory`-compatible CLI and config**: accepts standard `DanmakuFactory` flags and `DanmakuFactoryConfig.json` files (auto-loaded from the executable directory when present).
- **Rich live-chat rendering**: smooth Bilibili-style or constant-duration scrolling, SuperChat/Gift/Guard message-box cards, block rules and regex blacklists, and optional `--statmode` (`HISTOGRAM`, `TABLE`) overlays.

## Installation

### Pre-built Binaries

Download pre-built binaries for Linux (`gnu` / `musl`, x86_64 and aarch64), macOS (Apple Silicon and Intel), and Windows from the [releases page](https://github.com/hua0512/rust-srec/releases) (`danmaku-v*` tags).

### From Source

```bash
git clone https://github.com/hua0512/rust-srec.git
cd rust-srec

cargo build --locked --profile release-cli -p danmaku-cli
# Binary: ./target/release-cli/danmaku (or danmaku.exe on Windows)
```

## Usage

```bash
# Convert XML danmaku to ASS subtitles
danmaku -i input.xml -o output.ass

# Customize resolution, font, opacity, and smooth scrolling
danmaku -i input.xml -o output.ass -r 1920x1080 -N "Microsoft YaHei" -S 38 -O 180 --scroll-speed smooth --force

# Merge multiple inputs with per-file time shifts (in seconds)
danmaku -i part1.xml part2.xml -t 0 3600 -o merged.ass

# Save or inspect effective configuration
danmaku -r 1920x1080 -S 38 --save DanmakuFactoryConfig.json
danmaku -c

# Show all options
danmaku --help
```

## Development

```bash
cargo build --locked -p danmaku-cli
cargo nextest run --locked -p danmaku -p danmaku-cli
```

## License

Licensed under either of the [MIT License](../LICENSE-MIT) or the [Apache License, Version 2.0](../LICENSE-APACHE), at your option.
