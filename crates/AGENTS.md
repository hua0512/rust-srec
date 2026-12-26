# Library crates AGENTS.md

These notes apply to the library crates under `crates/`. [mesio](mesio/AGENTS.md), [platforms](platforms/AGENTS.md) and [clouddrive2](clouddrive2/AGENTS.md) also have guides of their own. Package names differ from directory names in three places: `crates/mesio` is `mesio-engine`, `crates/platforms` is `platforms-parser`, and the `mesio` package is the CLI in `mesio-cli/`.

Dependencies point one way, from extraction and engine crates down through processing, containers and codecs to primitives. `clouddrive2` depends on no other workspace crate. For a change to a shared contract, use the Cargo manifests to find the consumers that need validation, including the backend crates in `rust-srec/crates/`.

## Codec headers

- `aac`, `av1`, `h264`, `h265` and `h266` each read the complete headers of one codec. What they share is in `bytes-util` (bit and byte readers, the bit writer, `Error` and `Partial`), `expgolomb` and `h26x` (NAL units, `hvcC`/`vvcC` arrays, cropping, and the VUI syntax that H.264 and H.265 have in common). `codecs` only picks the parser for a configuration record.
- Container crates call these instead of parsing codec headers themselves. Use `parse_partial` when the picture size, profile or colours are enough: some encoders write parameter sets that are damaged after them.
- `h266::Sps` ends with the conformance window, because the colours follow all of the coding tool syntax. AV1 in MPEG-TS is not read, because its AOMedia specification is still a draft.
- Compare parser changes with FFmpeg's `trace_headers` bitstream filter, and with the conformance streams that ITU-T publishes for each video codec. `h264::Sps::write` has to return the bits of every SPS that was parsed.

## Processing crates

- `flv`: `FlvEncoder` (`writer_async.rs`) has no in-repo callers yet. It is kept for sending live FLV over the network, where the seeking `FlvWriter` cannot be used.
- `flv-fix`: the operator order in `FlvPipeline::build_pipeline` (`pipeline.rs`) is significant.

## Testing

Focus on malformed input for binary and wire formats, signing, redaction and auth helpers, stream-repair ordering, segment-engine state transitions, cancellation, backpressure and fault injection. Keep project contracts such as secret redaction in custom `Debug` output and compatibility with older wire formats.
