## rust-srec v0.10.0

This release adds CloudDrive2 uploads, Douyin radio and audio livestreams, a gallery of light-and-dark visual themes, redesigned session cards and consistent list pagination, plus Bigo, Douyin, Redbook and FLV recording reliability fixes and orientation-aware chat subtitles.

### Highlights
- **CloudDrive2 uploads** — new **Upload (CloudDrive2)** action uploads recordings to any drive mounted in CloudDrive2 after connecting once with the server address and an API token.
- **Douyin** — app-only radio and audio livestreams are now recorded, backup stream lines and consistent quality ordering are used, and bitrates, **Force Origin Quality** and danmaku connections are fixed.
- **Bigo Live** — original-stream checks reuse the notification account connection, recordings stay stable across PK sessions and timestamp jumps, live notifications recover faster and a **Restart listener** button reconnects them on demand.
- **Chat to subtitles** — each segment's orientation and aspect ratio is detected automatically so landscape and portrait streams no longer stretch danmaku, with new **Canvas Resolution** modes.
- **Web interface** — theme gallery with full light-and-dark styles, redesigned session cards, numbered pagination with a remembered page size and a consistent settings layout.
- **Platforms & recording** — Redbook share links and room-state detection, FLV timestamp repair fixes, rship v0.1.2 in the Docker image and `rust-srec://` licence activation links on desktop.

### Review before upgrading
- **Notification events API.** `GET /api/notifications/events` (and the `notification_event_log` MCP tool) now returns the standard paginated object (`items`, `total`, `limit`, `offset`) instead of a bare array.
- **Douyin bitrate filters.** Douyin bitrates are now reported in correct bps; if you entered kbps values in **Min Bitrate (bps)** or **Max Bitrate (bps)** as a workaround, change them to bps.

Full release notes: https://docs.srec.rs/en/release-notes/v0.10.0 · 中文版：https://docs.srec.rs/zh/release-notes/v0.10.0
