# mesio-engine AGENTS.md

Applies to `crates/mesio`, package `mesio-engine`: the HLS and DASH download engine. The [library crate rules](../AGENTS.md) apply too.

For changes to scheduling, storage or assembly, consult [the segment engine design](docs/HLS_ENGINE_ARCHITECTURE.md). The [README](README.md) has the session contract (guaranteed `items`, best-effort `events`).

- `MesioDownloader` is the only way to start a download. Give each public item one path, and keep test-only helpers behind `#[cfg(test)]`.
- `segment_engine/` is protocol-neutral and shared by HLS and DASH. `dash/manifest/` is pure MPD parsing and resolution with no I/O.

## Design decisions

Keep these unless the agreed scope changes them. Clarify a proposed reversal only when the decision is still open.

- No ffmpeg dependency for muxing or decryption and no third-party MP4/MPD crate: extend `crates/mp4`, citing the spec clause, fuzzed, never panicking.
- DRM (CENC) uses native ISO/IEC 23001-7 decryption in `crates/mp4` (`cenc`, `cbc1`, `cens`, `cbcs` for MPEG-DASH and HLS fMP4) with caller-supplied keys or a `KeyProvider`; without a configured provider, protected streams fail with `DownloadError::Unsupported`. Built-in CDM license acquisition and MPEG-TS `SAMPLE-AES` remain out of scope.

## Known limits kept on purpose

- HLS progress counts bytes from failed attempts (real network traffic).
- `DownloadError::StreamNetwork` keeps a string reason because rust-srec constructs it.
- The opt-in `vod_segment_timeout` only arms once a later segment has arrived.
- One slow VOD segment can hold the 80% byte window (skipping instead used to drop segments still in flight).
- A DASH encoder restart that reuses segment numbers ends through the 60 s stall watchdog.
- A video-only DASH Period waits up to `max_audio_lag` and reports `TrackStalled` (see `dash/mux.rs`).
