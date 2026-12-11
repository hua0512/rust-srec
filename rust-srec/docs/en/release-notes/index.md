# Release Notes

Track version updates, behavior changes, compatibility notes, and upgrade guidance for rust-srec.

## Unreleased

- [`unreleased`](./unreleased.md) <Badge type="warning" text="Preview" /> — no staged changes yet for the next release

## Latest release

- [`v0.10.0`](./v0.10.0.md) <Badge type="tip" text="Latest" /> — CloudDrive2 uploads, Douyin radio and audio livestreams, light-and-dark theme gallery, redesigned session cards and consistent list pagination, orientation-aware chat subtitles, plus Bigo, Douyin, Redbook and FLV recording fixes

## Archive

- [`v0.9.0`](./v0.9.0.md) — native Mesio CENC DRM decryption, direct FLV and M3U8 downloads, multi-GPU hardware transcoding, built-in chat-to-subtitles and visual style editor, redesigned post-processing timeline, recipes and part merging, rship and Aliyun Drive uploads, upload and notification proxies, richer Telegram notifications, batch detection and Bigo live notifications/original-quality recording, lighter MCP tool loading, desktop settings and remote server mode, plus redesigned dashboard, settings and reliability fixes

- [`v0.8.0`](./v0.8.0.md) — recorded and live chat over the video, Twitch H.265 and AV1, a low disk space notification and checks without an account, plus fixes for Bigo login requests, Mesio FLV recordings, cross-site requests, backups and the web interface

- [`v0.7.1`](./v0.7.1.md) — Windows portable notification registration, the Rust-Srec notification display name, and visible notification test errors

- [`v0.7.0`](./v0.7.0.md) — MPEG-DASH recording with Mesio, TikTok DASH streams and HTTP/2 downloads, live progress for workflow steps, redesigned engine settings and cleanup of partial files from interrupted jobs, plus fixes for HLS segments, webhook notifications, stuck copies and the web interface layout

- [`v0.6.0`](./v0.6.0.md) — multiple accounts per platform and saved proxies, API keys with a built-in MCP server, Baidu Netdisk uploads, lossless cutting of live recordings, automatic output cleanup, per-step workflow retries, TikTok danmu, Douyu App extraction and a reworked live player, plus a broad reliability pass over shutdown, recovery, pipelines and credential handling

- [`v0.5.1`](./v0.5.1.md) — event hooks removed in favor of notification channels, Bigo streamers picked up as soon as they go live, and turning a streamer off now clears its error and retry backoff

- [`v0.5.0`](./v0.5.0.md) — rebuilt add/edit streamer pages with the site derived from the link, per-streamer platform options and Streamlink stream lookup, visible uploads that record where files went, working email notifications, per-channel notification language, plus a broad reliability pass over recording, monitoring, pipelines, the database and the web interface

- [`v0.4.0`](./v0.4.0.md) — two new platforms (SOOP and Bigo Live), a rebuilt Mesio HLS recording engine, streamer bulk actions and list filters, automatic database cleanup, and a flash-free theme system, plus recorded-playback and pipeline-editor fixes

- [`v0.3.2`](./v0.3.2.md) — pipeline & recording reliability: end-of-session and paired post-processing wait for the files they need, resumed recordings keep consistent segment numbering, **Delete Source** no longer removes a converted video, and a temporary CDN failure no longer flips a live streamer offline

- [`v0.3.1`](./v0.3.1.md) — recording-session reliability follow-ups (fewer false endings on transient failures, cleaner schedule-end transitions, quieter out-of-schedule checks) plus GPU health monitoring on the System Health page and a faster, lighter `/api/health`

- [`v0.3.0`](./v0.3.0.md) — output-root write gate (#508), session lifecycle overhaul, priority-aware queue with new Queued badge, streamer check-history strip, rclone bandwidth & throughput controls, backend notification localization, Mesio `--disable-log-file`, and platform fixes for Huya and RedBook

- [`v0.2.1`](./v0.2.1.md) — recording correctness, session lifecycle fixes, Douyu updates, danmu statistics, and frontend stability improvements

Older releases will be listed here as new versions are published.
