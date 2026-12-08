# Release Notes

## `unreleased`

### Improvements

- **Bigo Live**: Original-stream checks and recordings now reuse the active **Notification Account** connection when they share the same proxy route (and use any HLS fallback URL BIGO includes there before asking the website), avoiding repeated guest logins on rotating proxies and login walls on fallback rooms; live notifications also match streamers more accurately across paired pushes to avoid unnecessary checks.
- **Redbook**: Added support for `xhslink.cn` and `/a/` or `/n/` share links alongside `xiaohongshu.com` and `rednote.com` direct livestream links, improved detection of live, restricted and banned rooms, fell back to anonymous requests when saved cookies omit `a1`, and spaced out checks per connection to avoid rate limits. See [Redbook](https://docs.srec.rs/en/platforms/others#redbook).

### Fixes

- Prevented recordings on platforms without danmu support (such as Redbook) from marking **Danmu Service** and **System Health** as degraded when **Record Danmu** is enabled.
