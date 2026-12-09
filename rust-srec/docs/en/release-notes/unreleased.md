# Release Notes

## `unreleased`

### Improvements

- **Chat to subtitles**: Automatically detects each segment video's orientation and aspect ratio natively for FLV, MP4/MOV and MPEG-TS (falling back to FFprobe for other containers) so mixed landscape and portrait streams no longer stretch or distort danmaku, and adapts the default paid message box to fit portrait canvases. You can switch **Canvas Resolution** between matching the aspect ratio on a 1080p baseline (the default when **Canvas Width** and **Canvas Height** are unset), matching the video's exact pixel resolution or using a fixed size, and preview both landscape and portrait framing in **Live Stage Preview**. See [Chat to subtitles](https://docs.srec.rs/en/reference/processors#danmaku-factory).

- **Bigo Live**: Original-stream checks and recordings now reuse the active **Notification Account** connection when they share the same proxy route (and use any HLS fallback URL BIGO includes there before asking the website), avoiding repeated guest logins on rotating proxies and login walls on fallback rooms; live notifications also match streamers more accurately across paired pushes and confirm subscriptions one streamer at a time. You can also click **Restart listener** from Bigo platform settings or the streamers-page alert banner to reconnect immediately, reset missed-notification fallback and re-confirm subscriptions without interrupting active recordings.
- **Redbook**: Added support for `xhslink.cn` and `/a/` or `/n/` share links alongside `xiaohongshu.com` and `rednote.com` direct livestream links, improved detection of live, restricted and banned rooms, fell back to anonymous requests when saved cookies omit `a1`, and spaced out checks per connection to avoid rate limits. See [Redbook](https://docs.srec.rs/en/platforms/others#redbook).
- **Douyin**: Added support for app-only radio and audio livestreams so their streams and danmaku can be recorded automatically instead of failing live detection. See [Douyin](https://docs.srec.rs/en/platforms/douyin).

### Fixes

- Prevented recordings on platforms without danmu support (such as Redbook) from marking **Danmu Service** and **System Health** as degraded when **Record Danmu** is enabled.
- **Bigo Live**: Prevented notifications for unmonitored or disabled streamers on the same BIGO account from resetting the missed-notification fallback, refreshed the notification connection once automatically when pushes stop arriving and improved original-stream recording stability by preventing secondary video streams (such as during PK sessions) from repeatedly splitting recordings, keeping ahead-of-video audio aligned across stream switches, recovering cleanly from sudden timestamp jumps or corrupted video frame offsets that previously caused multi-hour durations or playback stalls and ignoring muted-microphone silence frames without dropping adjacent audio.
- **FLV recordings**: Fixed timestamp repair oscillating between audio and video when the two tracks diverge, preserved audio order when audio runs far ahead of video and used the actual AAC audio sample rate so non-44.1 kHz streams stay smoothly timed without dropped frame rates or choppy audio.
- **Logging**: Fixed the `rust_srec` log level filter hiding platform extractor warnings and debug logs unless `platforms_parser` was configured separately.
