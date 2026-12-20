# Library crates AGENTS.md

These notes apply to the library crates under `crates/`. Repository-wide rules still apply. Package names differ from directory names in three places: `crates/mesio` is `mesio-engine`, `crates/platforms` is `platforms-parser`, and the `mesio` package is the CLI in `mesio-cli/`.

## Dependency layers

Lower layers never depend on higher ones. For a change to a shared contract, use the dependency map and Cargo manifests to identify which consumers need validation.

| Layer | Crates | Purpose |
| --- | --- | --- |
| Primitives | `bytes-util`, `expgolomb`, `media-types`, `amf0`, `tars-codec`, `process-utils`, `proxy-target` | Bit/byte readers, Exp-Golomb, shared `Resolution`/`SampleAspectRatio`/`Rotation`/`VideoGeometry`/`SplitReason`/codec info, AMF0, Tencent TARS codec (Huya), child-process helpers, the proxy endpoint and target types shared by `mesio-engine`, `platforms-parser`, and the backend (`srec-core` re-exports them) |
| Codecs | `aac`, `h264`, `h265`, `av1` | Bitstream headers, parameter sets, and VUI SAR extraction |
| Containers | `flv`, `ts`, `mp4`, `hls` | FLV tag/header parsing, writing and video geometry probing (incl. Enhanced RTMP, see `flv/enhanced-rtmp-v2.md`), MPEG-TS packets/PSI/PES/SCTE-35 and SPS video geometry probing (`ts::probe`), ISOBMFF/fMP4 boxes, seek-based video geometry probing (`mp4::probe`), track merging, and ISO/IEC 23001-7 CENC decryption, HLS segment data (`HlsData`, TS/fMP4 segments, stream profiles) |
| Processing | `pipeline-common`, `flv-fix`, `hls-fix`, `danmaku` | Generic processor pipeline and writer task; FLV and HLS repair/split operators; multi-format danmaku (XML/JSON/ASS) conversion, filtering, MsgBox and statistics ASS layout |
| Engine | `mesio` (`mesio-engine`) | HLS, MPEG-DASH and FLV downloader |
| Extraction | `platforms` (`platforms-parser`) | Platform stream URL extraction and danmaku (live chat) |
| Services | `clouddrive2` | CloudDrive2 remote upload client over gRPC-Web, with file hashing and a scripted fake server; depends on no other workspace crate |

Consumers: `rust-srec` uses every processing/engine/extraction crate; `mesio-cli` uses the engine and processing crates; `strev-cli` uses only `platforms-parser`; `danmaku-cli` wraps `danmaku` with a `DanmakuFactory`-compatible CLI.

## mesio-engine (`crates/mesio`)

For changes to scheduling, storage or assembly, consult the relevant sections of [the segment engine design](mesio/docs/HLS_ENGINE_ARCHITECTURE.md). See [the public API](mesio/README.md) for the session contract (guaranteed `items` vs. best-effort `events`).

- Public API: `MesioDownloader` is the only way to start a download. `lib.rs` re-exports the shared types at the crate root, protocol settings live in `dash`, `drm`, `flv` and `hls`, and every other module is crate-private. Give each public item one path, and keep test-only helpers behind `#[cfg(test)]`.
- `session.rs`: `MesioDownloader` and per-download `DownloadSession<T>`: guaranteed `items` stream, best-effort `events` stream, cancellation `handle`.
- `config.rs`, `source.rs`: shared HTTP/segment configuration (`DownloaderConfig`, `Segment*Config`), priority source failover.
- `segment_engine/` (crate-private): protocol-neutral core shared by HLS and DASH. `identity.rs` (segment identity), `store.rs` (authoritative lifecycle state), `reactor.rs` (scheduling), `budget.rs`/`throttle.rs` (byte budgets, backpressure), `fetch.rs` (download + decrypt), `assembler.rs` (ordered output).
- `hls/`: playlist watcher and planner in `engine/`, AES decryption, platform quirks (`twitch_processor.rs`, `soop_processor.rs`).
- `dash/`: `manifest/` is pure MPD parsing/resolution with no I/O (`parse.rs`, `resolve.rs`, `timeline.rs`, `template.rs`, `clock.rs`); `watcher.rs` refreshes MPDs; `planner.rs` picks segments per track; `mux.rs` muxes video and audio into one fMP4 stream emitted as `hls::HlsData`.
- `drm.rs`, `drm/`: Common Encryption (ISO/IEC 23001-7) key configuration (`DrmConfig`, `KeyProvider`, `StaticKeyProvider`) and post-assembler fMP4 decryption sink (`cenc_sink.rs`) shared by HLS fMP4 and DASH.
- `flv/`: FLV HTTP downloader.
- `rate_limit.rs`, `redact.rs`: rate limiting, URL/secret redaction for logs (proxy routing uses `proxy-target`).
- Tests: `src/hls/engine/tests.rs` (HLS engine and HLS/FLV sessions against a scripted mock origin), `tests/dash_engine.rs` (DASH through `MesioDownloader`), `tests/drm_engine.rs` (DASH and HLS fMP4 CENC decryption through `MesioDownloader`), `src/dash/manifest/fixture_tests.rs` (MPD fixtures); fixtures live in `tests/fixtures/`.

Keep these design decisions unless the agreed scope changes them. Clarify a proposed reversal only when the decision is still open.
- No ffmpeg dependency for muxing or decryption and no third-party MP4/MPD crate: extend `crates/mp4`, citing the spec clause, fuzzed, never panicking.
- DRM (CENC) uses native ISO/IEC 23001-7 decryption in `crates/mp4` (`cenc`, `cbc1`, `cens`, `cbcs` for MPEG-DASH and HLS fMP4) with caller-supplied keys or a `KeyProvider`; without a configured provider, protected streams fail with `DownloadError::Unsupported`. Built-in CDM license acquisition and MPEG-TS `SAMPLE-AES` remain out of scope.
- Known limits kept on purpose: HLS progress counts bytes from failed attempts (real network traffic); `DownloadError::StreamNetwork` keeps a string reason because rust-srec constructs it; the opt-in `vod_segment_timeout` only arms once a later segment has arrived; one slow VOD segment can hold the 80% byte window (skipping instead used to drop segments still in flight); a DASH encoder restart that reuses segment numbers ends through the 60 s stall watchdog; a video-only DASH Period waits up to `max_audio_lag` and reports `TrackStalled` (see `dash/mux.rs`).

## platforms-parser (`crates/platforms`)

- `extractor/factory.rs`: the `platform_registry!` table mapping URL regexes to extractors, and `ExtractorSelection` (built-in vs. streamlink fallback in `streamlink_extractor.rs`).
- `extractor/platform_extractor.rs`: the `PlatformExtractor` trait every platform implements.
- `extractor/batch_status.rs`: the optional `BatchStatusProbe` trait (live/offline for many channels in one anonymous request), found with `factory::batch_probe_for_url`; implementations in `platforms/{bilibili,twitch}/batch_status.rs`, tested against `serve_once` in `extractor/test_support.rs`.
- `extractor/platforms/<name>/`: one directory per platform. `builder.rs` is the extractor, `models.rs` holds API response types, `danmu.rs` is the chat provider; signing/auth helpers live beside them (`douyin/abogus.rs`, `bilibili/wbi.rs`, `douyu/app_sign/`, `huya/tars/`).
- `danmaku/`: provider trait, `registry.rs` (`ProviderRegistry::with_defaults` lists chat providers), shared WebSocket provider, XML writer, statistics.
- `media/`: `MediaInfo` and `StreamInfo` returned by extractors.
- Tests that hit live platforms are `#[ignore]`d; keep new ones that way.
- Platform notes:
  - TikTok's `cmaf` stream is a live DASH MPD and is opt-in (`format_opt_in`); FLV stays the default.
  - Douyu: the App endpoint gets origin quality only with the `token` built from the account's `acf_*` cookies (`app_token()` in `douyu/app.rs`). Signed-in Web needs the session cookies on `getEncryption` too, or signing returns 403. Wangsu URLs carrying a single non-zero `expire` (such as signed-out Web `expire=300`) keep the original parameter intact, append `&expire=0`, and record the unmodified URL in `StreamInfo::fallback_urls` so engines can fail over generically. `live_signed_in_playback` (ignored; set `DOUYU_COOKIES` and `DOUYU_LIVE_URL`) checks both paths against a real account.

Adding a platform touches, besides its directory: `extractor/platforms.rs`, the registry in `extractor/factory.rs` (a batch status probe, if any, attaches to the platform's entry with `; batch: PROBE`), `extractor/platform_configs.rs` if it has settings, `danmaku/registry.rs` if it has chat, `crates/platforms/README.md`, `strev-cli/src/commands.rs` (`list_platforms`), a backend migration seeding its `platform_config` row (e.g. `rust-srec/migrations/20260715000000_add_soop_platform.sql`) and `rust-srec/crates/srec-recorder/src/proxies/probe.rs`, frontend `src/lib/utils.ts`, `src/components/pipeline/constants.tsx` and `src/api/schemas/platform-configs.ts`, the docs pages under `rust-srec/docs/{en,zh}/platforms/`, and the platform lists in the root `README.md`/`README.zh-CN.md`.

## clouddrive2 (`crates/clouddrive2`)

- Speaks CloudDrive2's gRPC API as gRPC-Web over the caller's HTTP/1.1 `reqwest::Client`, with `prost` messages; no `tonic`. It knows nothing about rust-srec and depends on no `srec-*` crate.
- `proto/clouddrive.proto` is a trimmed copy of the official schema (source and version in its header). Copy message blocks verbatim from the official file, except `CloudDriveFile`, which keeps a trimmed set of fields. Then [regenerate](../CONTRIBUTING.md#common-commands-repo-root) the tracked `src/proto/clouddrive.rs`.
- `grpc_web.rs`: framing, trailers and status mapping. `client.rs`: typed calls, `Timeouts`, the upload channel. `hash.rs`: MD5 with block hashes, SHA-1 and PikPakSha1 (blocking). `model.rs`: the public value types. `server_url.rs`: server URL validation.
- `fake.rs`: the scripted fake server, public behind the `fake-server` feature for other crates' tests and always compiled for the crate's own. Extend it rather than writing another fake.
- Never log, format or return the API token; `Client`'s `Debug` redacts it.

## Processing crates

- `pipeline-common`: `Processor<T>` and `Pipeline<T>` (`processor.rs`, `pipeline.rs`), threaded pipelines (`channel_pipeline.rs`), generic writer task with file rotation (`writer_task.rs`), manual split control, progress reporting, `StreamerContext` (cancellation and shared state).
- `flv-fix`: `FlvPipeline::build_pipeline` in `pipeline.rs` fixes the operator order, which is significant: defragment → header check → split → GOP sort → duplicate filter (optional) → time consistency → timing repair → limit → time consistency → keyframe filler (optional) → script filter (the last two are skipped in pipe mode). Operators are in `operators/`, one per file. `writer_task.rs` owns FLV output files and patches `onMetaData` (duration, keyframe index) through `amf/` when a file closes. `script_modifier.rs` is a public post-hoc file patcher with no in-repo callers.
- `hls-fix`: operators in `operators/` (defragment, segment split, segment limiter), `pipeline.rs`, and `writer_task.rs` for TS/fMP4 output.

## Backend touchpoints

Backend consumers live in `rust-srec/crates/srec-engines/src/` (per-engine adapters, `mesio/` for this engine) and, in `rust-srec/crates/srec-recorder/src/`, `danmu/` (danmaku service), `credentials/platforms/` (platform login/cookie refresh), `monitor/` (live checks via extractors) and `proxies/`. `clouddrive2` is used in `rust-srec/crates/srec-processors/src/`: `clouddrive2.rs` (saved connection, probe) and `processors/clouddrive2/` (upload processor; its tests drive the fake server).

## Testing

Apply the root testing bar to library crates:

- **Do test**: binary/wire protocol parsing edge cases and malformed inputs, signing/redaction/auth helpers, stream-repair operator invariants and ordering, segment-engine state transitions, concurrency/cancellation/backpressure, and fault injection.
- Skip tests that only repeat derives, trivial getters/builders, struct literals, simple round trips or third-party behavior. Preserve project contracts such as secret redaction in custom `Debug` output and compatibility with older wire formats. Check for equivalent assertions in the relevant harness before adding duplicate coverage.
