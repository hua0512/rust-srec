## rust-srec v0.9.2

This release fixes missing footage in high-bitrate HLS and DASH recordings, FLV files that started without a picture after a split, missed HLS splits and seeking near the end of long FLV recordings. Recordings also use less memory when disk writes fall behind, and the Docker image now includes rship v0.1.3.

### Highlights
- **HLS and DASH recordings** — segments up to 128 MiB are no longer dropped, large DASH video segments wait for matching audio, late video dimensions no longer cause missed splits and codec switches no longer cause duplicate splits.
- **FLV recordings** — new files after a split or stream configuration change start with a picture, and seeking works near the end of long recordings.
- **Memory** — FLV, HLS and DASH recordings no longer build up memory when disk writes fall behind or a malformed stream lacks seekable frames.
- **Docker** — the image now includes rship v0.1.3, which checks that a moved file has not changed before deleting the source.

### Upgrade notes
No configuration or database migration is required from v0.9.1. FLV files can now run past the target size or duration while the recorder waits for a frame that can start a new file.

Full release notes: https://docs.srec.rs/en/release-notes/v0.9.2 · 中文版：https://docs.srec.rs/zh/release-notes/v0.9.2
