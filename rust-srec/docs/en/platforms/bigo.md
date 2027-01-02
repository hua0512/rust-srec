# Bigo Live

[Bigo Live](https://www.bigo.tv) is a global live-streaming platform for mobile and desktop creators.

## URL Format

```
https://www.bigo.tv/{site_id}
https://www.bigo.tv/{locale}/{site_id}
```

Examples:

- `https://www.bigo.tv/221338632`
- `https://www.bigo.tv/ja/221338632`
- Vanity slugs such as `https://www.bigo.tv/username`

## Batch detection and live notifications {#live-notifications}

Bigo supports two complementary ways to monitor many streamers efficiently when **Batch Detection** is turned on:

- **Anonymous batch status checks (no account required)**: rust-srec queries up to 500 Bigo streamers per request through BIGO's app servers without an account, once each streamer's first individual check has learned its BIGO account ID (refreshed every 24 hours). Offline streamers answered by a batch check need no individual request, and live rooms discovered by a batch check also supply viewer counts and stream start times.
- **Instant live notifications (optional signed-in account)**: choosing a **Notification Account** layers BIGO's own live-start pushes on top of batch checks. When a followed streamer goes live, BIGO notifies rust-srec and the streamer is checked immediately instead of waiting for the next poll; BIGO's public profile can take a moment to show the new stream, so the streamer is checked again a few times over the next minute.
- While live notifications are connected and working for a subscribed streamer, routine offline checks need no network request between periodic batch safety checks (every **10 minutes** by default, configurable via **Safety Check Interval** from 1 second to 24 hours, or the streamer's **Streamer Check** interval if longer). A first real check also runs after each reconnect or subscription confirmation. Whenever notifications fail (disconnected, not arriving, follow refused, or unsubscribed), routine polling automatically resumes at the streamer's **Streamer Check** interval using anonymous batch checks.
- Stream ends are not notified. They are noticed by the usual checks, as without notifications.

### Requirements for live notifications

Batch status checks need no account. Adding instant live notifications requires:

- **A signed-in BIGO account**, added on the Bigo platform's **Network** tab like any other [account profile](../concepts/configuration.md#account-profiles-and-selection). Use a dedicated account.
- rust-srec makes that account **follow every Bigo streamer you monitor** and turns on their live alerts. Streamers can see who follows them. rust-srec never unfollows: streamers you remove, turning notifications off and choosing another account all leave the follows in place.
- Live notifications must be enabled in that account's BIGO settings. When rust-srec connects, it checks the account's global live-notification setting and tries to turn it on automatically if it is off; if BIGO refuses, turn it on in the BIGO app.
- BIGO keeps one app session per account: opening the BIGO app with the same account disconnects rust-srec, and the other way round. Recordings never open a separate app login with this account, so they do not disconnect it; when live notifications are connected on the same proxy route, original-stream room lookups reuse that connection when the account is eligible for 1080p, and otherwise use a cached guest session (falling back to the shared connection if the guest lookup fails). Recordings use its cookies only if it is also chosen for recordings on the **Network** tab.

### Turning them on

1. Open **Settings** → **Platforms** → **Bigo** → **Specific**, section **Status Checks**.
2. Turn on **Batch Detection**. This immediately enables anonymous batch checks for up to 500 streamers per request.
3. Optionally choose an account under **Notification Account** to receive instant live notifications on top of batch checks, adjust **Safety Check Interval** if needed (default 10 minutes), then save.

The same section shows whether live notifications are connected, how many streamers BIGO has confirmed, and the last error. It also counts streams that checks found started without a notification; if that count grows, check that live notifications are enabled in the account's BIGO settings. Each Bigo streamer card shows how the streamer is monitored: **Notifications**, or **Polling · inconsistent** with the reason in its tooltip. A newly added streamer starts with an individual check to learn its BIGO account ID; once learned, it joins batch checks and, when a notification account is connected, BIGO is asked to confirm the follow. If BIGO refuses the follow or does not answer, rust-srec asks again after 30 seconds, waiting longer after each failure, up to 5 minutes.

If checks find 3 stream starts in a row that BIGO did not notify, rust-srec treats notifications as not arriving: until BIGO sends one again, all subscribed Bigo streamers fall back to routine checks at every **Streamer Check** interval (using anonymous batch checks), and the streamers page, the streamer cards and this section say so. This usually means the account is also signed in to the BIGO app, or its live notifications are off in its BIGO settings.

While live notifications are not connected to BIGO, Bigo streamers continue to be checked at their check interval (still using batch detection while **Batch Detection** is on). rust-srec reconnects after 2 seconds, waiting longer after each failure, up to 30 seconds. If BIGO reports the account as signed out, rust-srec refreshes its login. If the login has expired, the account is marked as needing a new login, like any account that needs attention, and notifications wait until it is signed in again. If BIGO still reports the account as signed out after a refresh, notifications are tried again every 15 minutes. If BIGO refuses the login, which usually follows a change of your network or proxy address, or the account being signed in elsewhere, such as in the BIGO app, rust-srec waits as after a failure but up to 5 minutes. Any change to the account or its proxy tries again at once, and so does **Reconnect now** in the status above while rust-srec waits to try again. If rust-srec stays disconnected for more than 5 minutes, the streamers page shows a warning.

[Notification channels](../concepts/notifications.md) can subscribe to *Bigo live notifications failing*, sent once when BIGO stops sending notifications or rust-srec has been disconnected for more than 5 minutes, and *Bigo live notifications restored*, sent when notifications start arriving again or the connection is restored.

A template's platform override or a streamer's **Platform options** tab can turn **Batch Detection** off: those streamers are then checked individually and not followed. Turning it on there enables anonymous batch checks for those streamers, while live notifications still follow the platform-level switch and account.

### Polling

Without a **Notification Account**, Bigo streamers are checked at every check interval (batched when **Batch Detection** is on, or one by one when it is off). Interval polling alone can notice a stream start up to one check interval late, so short streams can be missed without live notifications.

## Recording {#recording}

By default, rust-srec records the broadcaster's original stream: the one the BIGO app plays, from BIGO's app servers. It needs no account and keeps the quality the broadcaster sends, often 720p or 1080p in HEVC (H.265) and sometimes H.264, where the website offers a smaller H.264 stream of about 540p. These recordings are FLV files made by the Mesio engine: a configured Mesio engine is used with its settings, and any other engine is replaced by the default Mesio engine for them. If the connection drops, rust-srec reconnects up to three times and the recording continues, in the same file unless BIGO's servers switch the stream to another resolution or codec. If only the sound stops arriving, rust-srec reconnects the sound on its own and the video keeps recording. A recording ends when the room ends, or when the stream stops sending anything after it ran for a while; the next check then tells whether the streamer is still live. Not every browser can play HEVC; for the others, the server converts the video to H.264 while you watch, which needs FFmpeg.

The website's HLS stream is recorded instead:

- when a stream password is set (the platform's default applies to every streamer);
- for rooms with several hosts, whose combined picture only the website has;
- when BIGO's app servers repeatedly could not be reached from your network, or BIGO turned your network away three times in a row, in the last 5 minutes (while no live-notification connection is active on the same proxy route), or the broadcaster's original stream failed to record during the current broadcast (for up to 30 minutes);
- when **Record the original stream** is turned off.

**Preferred Formats** with `hls` first tries the website's stream first, and the original stream when the website's fails. The website's stream can need an account (see **Authentication** below): a login request for it fails the check without trying the original stream.

<Callout type="warning" title="FFmpeg version for HEVC recordings">

Post-processing HEVC FLV files, and playing them in a browser without HEVC, needs FFmpeg 6.1 or newer. The Docker image and the desktop app for Linux bring a current build along; for other installations, make sure the `ffmpeg` they use is recent enough.

</Callout>

## Features

- ✅ [Original stream](#recording) from BIGO's app servers, without an account (HEVC or H.264, as the broadcaster sends it)
- ✅ The website's HLS stream as the fallback (one quality, typically ~540p portrait)
- ✅ [Batch status detection](#live-notifications) for up to 500 streamers per request, without an account (with viewer counts and stream start times)
- ✅ [Live notifications](#live-notifications) through an optional signed-in account (recommended for instant start detection)
- ✅ Live status from the room's public profile, without an account
- ✅ Danmaku collection (guest WebSocket: public chat and gifts)
- ✅ Password-protected rooms (through the website's stream)
- ❌ Choosing a quality: each stream comes in one quality
- ❌ Separate recordings of each host in a room with several hosts
- ✅ Signed-in session from pasted cookies (for when Bigo asks for a login before handing out the website's stream)

## Configuration

Platform options are under **Settings** → **Platforms** → **Bigo**. Public rooms usually need nothing — add a URL and record — but set up [live notifications](#live-notifications) to notice stream starts within seconds. If checks of a live room fail with a login-required error, the website's stream was needed: add an [account profile](../concepts/configuration.md#account-profiles-and-selection) with cookies from a logged-in browser; see **Authentication** below.

| Option | Default | Description |
|--------|---------|-------------|
| **Record the original stream** (`native_stream`) | on | Records the broadcaster's [original stream](#recording), with the website's stream as the fallback. Turned off, only the website's stream is recorded. |
| **Stream Password** (`stream_password`) | empty | Default password for locked rooms. Override per streamer with `?pwd=...` on the URL. Set on the platform, it applies to every Bigo streamer, which then records only the website's stream. |
| **Batch Detection** (`batch_detection`) | off | Turns on anonymous [batch status checks](#live-notifications) (up to 500 streamers per request) and, when a **Notification Account** is also chosen, [live notifications](#live-notifications). A template or streamer can opt out. |
| **Notification Account** (`notification_account`) | none | Optional signed-in account that receives instant live notifications on top of batch checks. Set on the platform only. |
| **Safety Check Interval** (`notification_safety_check_secs`) | 10 minutes (`600`) | How often subscribed streamers run a batch safety check while live notifications are working (1 second to 24 hours). Routine polling resumes at **Streamer Check** automatically whenever notifications fail. Set on the platform only. |

### Password rooms

1. Set `stream_password` at the platform (or streamer) level, **or**
2. Append `?pwd=yourpassword` to the streamer URL (URL wins over the platform default).

Without a password, locked rooms fail with a private-content error.

### Danmaku

When danmaku is enabled for the streamer:

- **Recorded**: public chat and gifts (guest WebSocket; no account needed). During a PK, gifts to the other host are left out. A mystery box is recorded as the box, not as what it contained.
- **Prices**: Gifts are saved with their price in diamonds and an estimate in yuan. See [Gift prices](../guides/danmu.md#gift-prices).
- **Not supported**: sending chat, enter notices, hearts, follow/share notices.

<Callout type="info">

- **Quality**: The original stream's resolution and codec (HEVC or H.264) are the broadcaster's; BIGO's servers pick which version a connection gets, so they can differ between recordings, and a change during a recording starts a new file. The website's stream is one media playlist per room, usually mid-quality portrait video around **480p–540p** (for example ~480×854 H.264). Both are labeled `live`; choose between them with **Preferred Formats** (`flv` for the original stream, `hls` for the website's).
- **Live status**: Whether a room is live comes from its public profile, which Bigo answers without an account and is never sent one, so an account never makes a live room read as offline. A check of an offline room is one request.
- **Authentication**: The original stream never uses an account. The website's stream comes from a second request, made only when that stream is tried, which uses the account if one is selected and the room password if one is set; account cookies are never sent to media servers during recording or playback. Bigo may ask for a login there, for example on some networks or after many requests from the same network. Such checks fail with a login-required error instead of showing the room as offline; add an account to fix them. Copy the `uniqid` cookie value from a browser where you are logged in (under **Application → Cookies** for `https://www.bigo.tv`, or copy the full `Cookie` header from the **Network** tab; do not use `document.cookie`, which cannot read `HttpOnly` cookies like `uniqid`). When `uniqid` is present, only `uniqid` is sent to Bigo's APIs. rust-srec does not poll Bigo accounts on a timer; it verifies whether the login still works only when Bigo refuses a request, when live notifications report the account as signed out, or when you click **Refresh**. An expired login is marked as needing a new login. A working one, which Bigo sometimes turns away for a while, for example after many requests, rests for 30 minutes and is then tried again (click **Refresh** on the account to clear the cooldown and retry right away). Receiving chat does not need an account.
- **Restricted accounts**: Bigo sometimes restricts an account without signing it out, and such an account sees every room as offline. When the public profile shows a room as live but the account sees it offline, rust-srec looks the room up on BIGO's app servers without an account. If the room has ended, it reads as offline. Otherwise the profile and the account are asked again a few seconds later, as they can disagree for a moment when a stream starts or ends. If the profile still shows the room as live and the account still sees it offline, the account is treated like one Bigo turned away: it rests for 30 minutes and is then tried again, and a pool with failover moves on to its next account. A room broadcast for the BIGO app only has no website stream for any account, so for such a room the website's stream fails with an error instead, the original stream is still used when it can be, and the account does not rest.
- **Checking without an account**: Bigo accounts are optional under every selection mode, including **Fixed account**. When no selected account can be used—for example because it is cooling down or needs a new login—live-status checks, original-stream recordings and public website-stream checks continue without an account. Only rooms where Bigo requires a login for the website's stream wait for an account to recover.

</Callout>
