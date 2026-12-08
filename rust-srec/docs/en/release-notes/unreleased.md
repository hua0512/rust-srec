# Release Notes

## `unreleased`

### Improvements

- **Bigo Live**: Original-stream checks and recordings now reuse the active **Notification Account** connection when they share the same proxy route (and use any HLS fallback URL BIGO includes there before asking the website), avoiding repeated guest logins on rotating proxies and login walls on fallback rooms; live notifications also match streamers more accurately across paired pushes and confirm subscriptions one streamer at a time. You can also click **Restart listener** from Bigo platform settings or the streamers-page alert banner to reconnect immediately, reset missed-notification fallback and re-confirm subscriptions without interrupting active recordings.
- **Redbook**: Added support for `xhslink.cn` and `/a/` or `/n/` share links alongside `xiaohongshu.com` and `rednote.com` direct livestream links, improved detection of live, restricted and banned rooms, fell back to anonymous requests when saved cookies omit `a1`, and spaced out checks per connection to avoid rate limits. See [Redbook](https://docs.srec.rs/en/platforms/others#redbook).

### Fixes

- Prevented recordings on platforms without danmu support (such as Redbook) from marking **Danmu Service** and **System Health** as degraded when **Record Danmu** is enabled.
- **Bigo Live**: Prevented notifications for unmonitored or disabled streamers on the same BIGO account from resetting the missed-notification fallback, and prevented concurrent secondary video streams (such as during PK sessions) from repeatedly splitting original-stream recordings.
- **FLV recordings**: Fixed timestamp repair oscillating between audio and video when the two tracks diverge after a segment split, preventing dropped frame rates and choppy audio.
- **Logging**: Fixed the `rust_srec` log level filter hiding platform extractor warnings and debug logs unless `platforms_parser` was configured separately.
