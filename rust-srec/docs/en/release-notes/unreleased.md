# Release Notes

## `unreleased`

### Improvements

- **Bigo Live**: Original-stream checks and recordings now reuse the active **Notification Account** connection when they share the same proxy route (and use any HLS fallback URL BIGO includes there before asking the website), avoiding repeated guest logins on rotating proxies and login walls on fallback rooms; live notifications also match streamers more accurately across paired pushes to avoid unnecessary checks.
