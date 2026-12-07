# Release Notes

## `unreleased`

### Improvements

- **Bigo Live**: Original-stream checks and recordings now reuse the active **Notification Account** connection when they share the same proxy route, avoiding repeated guest logins that fail on rotating proxies, and fall back to fresh non-pooled connections when a proxy is configured without live notifications.
