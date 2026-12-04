# SOOP

[SOOP](https://www.sooplive.co.kr), formerly AfreecaTV, is a Korean live streaming platform.

## URL Format

```
https://play.sooplive.co.kr/{channel_id}
https://play.sooplive.com/{channel_id}
https://play.afreecatv.com/{channel_id}
https://ch.sooplive.co.kr/{channel_id}
https://ch.sooplive.com/{channel_id}
https://m.sooplive.co.kr/{channel_id}
https://m.sooplive.com/{channel_id}
```

The `ch.*` (channel page) and `m.*` (mobile) subdomains are accepted alongside `play.*`. Broadcast URLs that include a broadcast number are also supported:

```
https://play.sooplive.com/{channel_id}/{broadcast_number}
```

## Features

- ✅ HLS streams with multiple qualities (`original`, `hd4000`, `hd`, `sd`, …)
- ✅ Login-required broadcast support (account or cookies)
- ✅ Password-protected room support
- ✅ Danmaku collection (guest WebSocket: public chat and gifts)
- ❌ Sending chat (guest receive only)

## Configuration

Platform options are under **Settings** → **Platforms** → **SOOP**. Public rooms need no config.

| Option | Default | Description |
|--------|---------|-------------|
| **Stream Password** (`stream_password`) | empty | Default password for locked rooms. Override per streamer with `?pwd=...` on the URL. |
| **Split On Title Change** (`split_on_title_change`) | off | Start a new recording file when the live stream title changes (requires **Record Danmu**). See [Splitting recordings on title change](./index.md#split-on-title-change). |

Login-required (e.g. 19+) broadcasts need an [account profile](../concepts/configuration.md#account-profiles-and-selection) with a SOOP username and password, or pasted cookies; prefer cookies for permanently restricted channels. See **Authentication** below.

### Password rooms

1. Set `stream_password` at the platform (or streamer) level, **or**
2. Append `?pwd=yourpassword` to the streamer URL (URL wins over the platform default).

Without a password, locked rooms fail with a private-content error.

### Danmaku

When danmaku is enabled for the streamer:

- **Recorded**: public chat and gifts (balloons, chocolate, superchat, subscription, …) on open rooms; guest WebSocket, no account needed.
- **Not supported**: sending chat, full enter-notice taxonomy.

Login-gated adult rooms need an account profile with cookies (or a username and password for video) before chat metadata is available.

<Callout type="info">

- **Quality**: Each public quality is resolved lazily with a short-lived AID key just before download.
- **Authentication**: Add an account profile with a username and password for login-required streams. Session cookies are validated via SOOP private info, re-minted when invalid, and saved to that profile so later polls reuse the session. A profile can also hold pasted cookies. If saving a new session fails, the check still succeeds and a notification reports it.

- **Network**: Outside supported regions SOOP often returns a GDPR geo stub (`RESULT=0` with `GDPR=true`) instead of live metadata. Use a Korean network or [proxy](../concepts/configuration.md#proxies); rust-srec reports this as a region error rather than “offline”.
- **Recording**: Placeholder “preloading” segments in SOOP playlists are skipped so they are not written into the file.

</Callout>

## Separate account profiles

Each SOOP profile holds its own login; updating or re-login on one profile never changes another
profile's material. Use
[fixed selection or a pool](../concepts/configuration.md#account-profiles-and-selection) to
choose which account handles a recording.
