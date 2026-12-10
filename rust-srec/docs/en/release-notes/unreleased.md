# Release Notes

## `unreleased`

### New features

- **CloudDrive2 uploads:** A new **Upload (CloudDrive2)** action uploads recordings to any drive mounted in CloudDrive2, with nothing extra to install: connect once on the **CloudDrive2 Connection** card with the server address and an API token. Existing files at the destination are never replaced. See [CloudDrive2](https://docs.srec.rs/en/reference/processors#clouddrive2-clouddrive2).

### Improvements

- **Settings**: Unified the full-width layout, page headers and section cards across **Engines**, **Proxies**, **API Keys**, **Logging**, **Backup & Restore**, **License**, **Appearance & Language**, **Desktop**, and the platform, template and engine editors so every settings page shares a consistent look.
- **Appearance & Language**: Redesigned the theme switcher with an expanded gallery of full light-and-dark visual styles alongside the existing accent colours, applied consistently across the sidebar, header, cards, dialogs, player, workflow editor and desktop splash screen. You can switch themes and light or dark mode from the header **Switch Theme** menu, fine-tune corner radius and per-mode colours under **Color & Corner Overrides** or paste custom themes under **Advanced · Import Custom CSS** with upfront validation.
- **Chat to subtitles**: Automatically detects each segment video's orientation and aspect ratio natively for FLV, MP4/MOV and MPEG-TS (falling back to FFprobe for other containers) so mixed landscape and portrait streams no longer stretch or distort danmaku, and adapts the default paid message box to fit portrait canvases. You can switch **Canvas Resolution** between matching the aspect ratio on a 1080p baseline (the default when **Canvas Width** and **Canvas Height** are unset), matching the video's exact pixel resolution or using a fixed size, and preview both landscape and portrait framing in **Live Stage Preview**. See [Chat to subtitles](https://docs.srec.rs/en/reference/processors#danmaku-factory).

- **Bigo Live**: Original-stream checks and recordings now reuse the active **Notification Account** connection when they share the same proxy route (and use any HLS fallback URL BIGO includes there before asking the website), avoiding repeated guest logins on rotating proxies and login walls on fallback rooms; live notifications also match streamers more accurately across paired pushes and confirm subscriptions one streamer at a time. You can also click **Restart listener** from Bigo platform settings or the streamers-page alert banner to reconnect immediately, reset missed-notification fallback and re-confirm subscriptions without interrupting active recordings.
- **Redbook**: Added support for `xhslink.cn` and `/a/` or `/n/` share links alongside `xiaohongshu.com` and `rednote.com` direct livestream links, improved detection of live, restricted and banned rooms, fell back to anonymous requests when saved cookies omit `a1`, and spaced out checks per connection to avoid rate limits. See [Redbook](https://docs.srec.rs/en/platforms/others#redbook).
- **Douyin**: Added support for app-only radio and audio livestreams so their streams and danmaku can be recorded automatically instead of failing live detection. See [Douyin](https://docs.srec.rs/en/platforms/douyin).
- **Desktop**: Added support for `rust-srec://` licence activation links so you can activate or replace a licence directly from the browser with an in-app confirmation prompt before any change is applied.

### Fixes

- Prevented recordings on platforms without danmu support (such as Redbook) from marking **Danmu Service** and **System Health** as degraded when **Record Danmu** is enabled.
- **Bigo Live**: Prevented notifications for unmonitored or disabled streamers on the same BIGO account from resetting the missed-notification fallback, refreshed the notification connection once automatically when pushes stop arriving, asked BIGO again within minutes when it refuses or does not answer a streamer's follow instead of leaving that streamer on polling until the next reconnection, and improved original-stream recording stability by preventing secondary video streams (such as during PK sessions) from repeatedly splitting recordings, keeping ahead-of-video audio aligned across stream switches, recovering cleanly from sudden timestamp jumps or corrupted video frame offsets that previously caused multi-hour durations or playback stalls and ignoring muted-microphone silence frames without dropping adjacent audio.
- **FLV recordings**: Fixed timestamp repair oscillating between audio and video when the two tracks diverge, preserved audio order when audio runs far ahead of video and used the actual AAC audio sample rate so non-44.1 kHz streams stay smoothly timed without dropped frame rates or choppy audio.
- **Logging**: Fixed the `rust_srec` log level filter hiding platform extractor warnings and debug logs unless `platforms_parser` was configured separately.
