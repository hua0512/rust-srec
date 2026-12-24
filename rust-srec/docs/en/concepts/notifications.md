# Notification System

Rust-Srec records notification events and can deliver selected events to external channels. Channel delivery is configured independently from the interface language and from browser-only notifications.

```mermaid
flowchart LR
  E[Stream, download, pipeline, system, credential events] --> L[Notification event log]
  E --> S[Per-channel subscriptions]
  S --> P[Priority filter]
  P --> R[Retry and circuit breaker]
  R --> C[External channel]
  E --> B[Browser or desktop notification]
```

## Configure an External Channel

1. Open **Settings → Notifications** and select **Add Channel**.
2. Choose Webhook, Telegram, Gotify, or Email and enter a recognizable channel name.
3. Set **Minimum Priority**, message language, **Enabled**, and how the channel connects under **Proxy**.
4. Save the channel, then use its test action. A saved channel is not proven until the receiver gets the test.
5. Open the subscription manager and select the event types that should be sent to that channel.

Channel settings and subscriptions are separate. Creating a destination without subscribing it to events does not make it receive every event automatically.

## Available Destinations

| Destination | Web interface | Requirements |
|---|---|---|
| Webhook | Create, edit, test | HTTPS endpoint; optional headers or auth |
| Telegram | Create, edit, test | Bot token and chat ID |
| Gotify | Create, edit, test | Server URL and application token |
| Email | Create, edit, test | SMTP host, sender, recipients; credentials optional only when the relay permits it |
| Discord | Existing channels are shown; new Discord channels cannot be created in the form (marked as coming soon) | Discord webhook URL; create through the API |
| Web Push | Configure per browser | VAPID keys and HTTPS, or localhost |
| Live polling | Configure per browser | The application tab must remain open |
| Desktop notification | Desktop build only | Operating-system notification permission |

Discord delivery works for channels created through the API, but the web form does not offer it for new channels yet.

## Priority

Priorities use a 0-10 numeric scale in the API and UI settings:

| Level | Value | Examples |
|---|---:|---|
| Low | 2 | Stream offline, segment progress, pipeline start/completion |
| Normal | 5 | Stream online, download completion, recoverable download error, system startup/shutdown, streamer checks restored, chat reconnected, Bigo live notifications restored |
| High | 8 | Non-recoverable download error (`DownloadError`), download rejection (`DownloadRejected`), pipeline failure, credential refresh failure, credentials unavailable, platform rate limited, streamer checks failing, chat disconnected, Baidu Netdisk re-login failure, Bigo live notifications failing |
| Critical | 10 | Fatal error, output path inaccessible, out of space, invalid credential |

*Platform rate limited* is sent when a platform starts limiting requests on one connection. It names the connection (direct connections, the system proxy, or a saved proxy by name) and the time requests on it resume; other connections keep working. See [rate limits per connection](./configuration.md#proxy-rate-limits).

*Streamer checks failing* is sent once when a streamer's checks or recordings have failed enough times in a row that rust-srec starts waiting longer between retries, on any platform. The count is the streamer's [offline check count](../reference/configuration-overrides.md#offline-detection-and-download-failure-recovery-share-one-count), at least 2. It names the platform and the last error. *Streamer checks restored* follows when a status check succeeds again or a recording makes progress again. Clearing the errors by hand sends no restored notification. Going live alone doesn't send one either; it follows once the new recording makes progress.

*Chat disconnected* is sent once when a recording has been without its chat connection for 5 minutes. The video keeps recording. *Chat reconnected* follows when chat works again; nothing more is sent if the recording ends first. See [interrupted sessions](../guides/danmu.md#understand-live-and-interrupted-sessions).

All five external channels apply the same enabled/priority policy. Their test action sends a Normal-priority startup event whatever the channel's minimum, so a channel set to High or Critical can still be tested; a disabled channel cannot.

A channel filters events below its minimum. The API also accepts the legacy labels `low`, `normal`, `high`, and `critical` where documented; `info` is not a valid priority.

## Language

Each external channel can follow the server language or override it with `en` or `zh-CN`. `RUST_SREC_LOCALE` sets the default for backend-rendered messages. This is independent of the language selected by a user in the web interface.

## Proxy {#proxy}

Webhook, Telegram, Gotify and Discord channels each choose how they connect under **Proxy**: **Inherit** (the default) follows the global **Default proxy**, or the channel uses **Direct**, **System proxy** or a [saved proxy](./configuration.md#saved-proxies) of its own. Use it where a destination is blocked, such as Telegram from mainland China. No restart is needed: a change to the channel applies to notifications queued after it and to tests, and the Default proxy and the saved proxy's details are read again before each delivery. A channel naming a proxy that no longer exists fails to deliver rather than connecting directly, and a saved proxy cannot be deleted while a channel uses it. See [Proxies](./configuration.md#choosing-a-proxy) for what each choice does.

Email channels always connect to the mail server directly: SMTP cannot go through these proxies, so the email form shows no proxy choice and the API accepts only Inherit for them. Browser push always follows the Default proxy.

## Telegram Formatting {#telegram-formatting}

Telegram, Discord, Email, and Gotify share a structured notification layout with local-timezone timestamps (following `TZ` / server time), key-value fields, usage progress bars for disk and queue alerts, and direct links when **Public Web URL** (under **Settings → Global → External Access**) or `RUST_SREC_PUBLIC_URL` is configured.

Each Telegram channel provides the following presentation and delivery controls alongside a live chat preview in the web form:

- **Message style**: **Card (rich layout)** (default) renders a structured card with a bold header, quoted status block, inline-code metadata, collapsible long error details, and an italic footer; **Compact** condenses the summary into a few lines; **Plain text** sends unformatted text. Formatted styles use Telegram's explicit entities so dynamic stream titles stay literal and never break markup. Legacy `parse_mode` values (`HTML`, `Markdown`, `MarkdownV2`, or empty for plain text) remain supported; unknown values return a configuration error.
- **Live recording card** (on by default): tracks one Telegram message per recording and updates it in place as the recording moves from live to recording, finished, post-processing, and offline. Failure alerts (download errors, download rejections, and post-processing failures) and chat connection alerts still post a threaded reply alert beneath the card so they stand out.
- **Live cover photo** (on by default): fetches the stream cover art server-side and attaches it to **Stream online** alerts as a photo card, automatically falling back to a text card if the cover image cannot be fetched, validated, or uploaded.
- **Action buttons** (on by default): adds inline buttons below messages to open the live room or jump straight to the recording, job, streamer, or health page in the Web UI. Telegram only accepts public domain or non-loopback URLs for inline buttons, so local addresses such as `localhost` are omitted automatically.
- **Silent delivery**: suppresses sound and vibration for lower-priority events (**Silence Low priority** by default, or choose **Never silent (always alert)**, **Silence Low & Normal**, or **Only alert on Critical**).
- **Disable link previews** (on by default): hides web page preview cards inside text notifications.
- **Forum topic routing (optional)**: set a **Default topic ID** and optional per-category thread IDs (**Stream topic ID**, **Recording topic ID**, **Post-processing topic ID**, and **System & alerts topic ID**) to route events into separate topics inside a Telegram Forum supergroup.

Long messages are truncated on character boundaries within Telegram's 4,096 UTF-16-unit text limit (1,024 for photo captions). See the [Telegram Bot API](https://core.telegram.org/bots/api#sendmessage).

## Web Push

Generate a VAPID key pair and set all three variables before starting the backend:

```bash
docker run --rm ghcr.io/hua0512/rust-srec-vapid:latest
```

```dotenv
WEB_PUSH_VAPID_PUBLIC_KEY=...
WEB_PUSH_VAPID_PRIVATE_KEY=...
WEB_PUSH_VAPID_SUBJECT=mailto:operations@example.com
```

Then open **Settings → Notifications**, enable Web Push for the current browser, grant browser permission, choose priority, and send a test. Browsers require a secure context; use HTTPS outside localhost.

## Delivery Behavior

Transient external-channel failures retry with backoff. Repeated failures temporarily pause a channel; exhausted deliveries are retained as failures. These mechanisms do not guarantee delivery. Test a channel after changing its settings and use a second destination for critical events.

When the ordinary notification queue is full, the oldest pending notification and its retries are removed. A zero queue limit disables ordinary delivery. Sends still in progress for the removed notification are cancelled. Internal alerts such as credential, platform-throttling and output-path events are dropped rather than delayed when the 1,024-event notification queue is full; `notification_stats.dispatch_dropped` counts them. Notifications already accepted before a channel edit continue using the original destination; failed reloads retain the loaded configuration.

Web Push uses a separate 2,048-event queue. When full or unavailable, it drops new events at every priority, including critical. Drops are counted by `notification_stats.web_push_dropped` and are not replayed. Event history and external channels continue independently. Oversized push payloads fail before sending; shutdown attempts to send queued events within its time limit.

Email is sent immediately for each event; a `batch_window_secs` field in saved email settings is ignored. For channel implementations and delivery-worker contracts, see [Notification internals](../development/notifications.md).

## Critical Storage Events

- `out_of_space` is sent when a disk holding recordings or the database reaches 95% used. It is sent once for each recordings folder or database folder on that disk; another one follows only after usage has dropped below 80% and then reached 95% again, or after a restart while the disk is still that full.
- `output_path_inaccessible` means the [output-root write gate](../development/architecture.md#output-root-write-gate) has blocked new recording work because a tracked root cannot be written.

Freeing genuine disk exhaustion can recover automatically after the next probe. A stale Docker bind mount may require a container restart; see [Storage and Capacity](../operations/storage.md).

<LegacySection id="queue-and-web-push-delivery">

This section is now in [Notification System](./notifications.md#delivery-behavior).

</LegacySection>

<LegacySection id="backend-notification-interfaces">

This section is now in [Notification internals](../development/notifications.md#backend-notification-interfaces).

</LegacySection>
