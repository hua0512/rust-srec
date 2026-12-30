# Record chat and view statistics

## Enable chat recording

1. Check the [platform guide](../platforms/) for danmu support and any login requirements.
2. Turn on **Record chat** (`record_danmu`) in global settings, or override it for a platform, template, or streamer.
3. Record a live stream and open it under **Recordings** to inspect chat files and statistics.

Video and chat files are associated by recording part. Steps under **Part + chat ready** wait for both files before processing them. See [post-processing stages](../concepts/pipeline.md#pipeline-triggers) and the [burn-in example](../concepts/pipeline.md#example-burn-chat-in) for subtitle conversion and burn-in.

## Watch a recording with its chat

Playing a video from a recording's page shows its recorded chat over the picture, timed to the video. Chat messages and super chats are shown; gifts are not. The speech-bubble button in the player controls hides or shows the chat; in a narrow player it moves into the settings panel as **Show chat**. When the screen is full, extra messages are skipped rather than stacked on top of each other.

The sliders button next to it opens **Chat settings**:

- **Hide**: scrolling, top, bottom, coloured messages, or super chats.
- **Opacity**, **Font size** and **Speed**.
- **Display area**: keep the chat in the top quarter, half or three quarters of the picture, or let it use all of it. A smaller area keeps it off subtitles and thins out a busy chat.
- **Merge repeated comments**: the same message sent several times within 10 seconds appears once, with a count.
- **Pause a comment on hover**: stops a message under the mouse pointer so it can be read, and shows who sent it.
- **Show activity above the progress bar**: a strip showing where the chat is busiest.
- **Blocklist**: hide messages containing a word, or everything from a user name. Words match regardless of case; user names must match exactly.

The settings and blocklist are remembered in this browser and apply to every recording. **Reset** restores the display settings but keeps the blocklist.

The chat only appears while its XML file is kept. A workflow that converts the XML and deletes the original leaves the video without it.

## Watch a live stream with its chat

A live stream played on the **Watch a stream** page shows its chat over the picture as it arrives, on platforms whose chat rust-srec can read (see the [platform guide](../platforms/)). Each player in the grid shows the chat of its own stream.

The same button and **Chat settings** apply, except the activity strip, which only a recording has. Super chats appear at the top. With **Merge repeated comments** on, a repeat of a message within 10 seconds is hidden, without a count.

Live chat is not saved for later: messages sent while the video is paused or buffering are skipped. While the chat is hidden, the player does not receive it at all. A dropped chat connection reconnects on its own.

## Configure the summary

Use **Chat Statistics** to choose ranking lengths, highlight count, activity intervals, and tracking capacity. These settings follow the same configuration hierarchy as recording settings. [The field reference](../reference/settings.md#danmu-statistics) lists defaults and limits.

Clicking a highlight marker on the activity timeline or a card under **Highlights** on the recording's page jumps the player directly to that moment with a short lead-in. Disabling the summary still records chat files, but stops computing and saving the summary containing viewer names. Estimated counts are marked with `≈`. Gifts appear only for platforms that report them.

**Top Gifters** ranks viewers by what they spent, in the platform's own currency, or in yuan on Bilibili, where super chats and guard purchases count too. Viewers who sent only free gifts come last. When none of the gifts have a [price](#gift-prices), the ranking is by the number of gifts.

## Understand live and interrupted sessions

Published danmu statistics persist roughly once a minute (`60s`) during recording, while the crash-recovery aggregator checkpoint is saved every **5 minutes** (`300s`). After a restart, saved counts resume from the last checkpoint, so an unclean crash can lose up to 5 minutes of checkpoint state. Long sessions reduce timeline resolution to retain the full recording period.

If the chat connection is lost, the video keeps recording and rust-srec keeps reconnecting until the recording ends. The streamer card shows **Chat reconnecting** until the new connection has held for 30 seconds. An outage longer than 2 minutes also appears in **System Health**, and after 5 minutes rust-srec sends the **Chat disconnected** [notification](../concepts/notifications.md#priority). Chat sent during an outage cannot be recovered.

If [**Use the account for**](../concepts/configuration.md#account-profiles-and-selection) is set to a choice that includes chat but no account can be used, chat is collected signed out and the streamer card shows **Chat signed out**. Messages that need a login, such as Douyin gifts, are then missing. After you fix the account, chat uses it from the next recording, or when the current one reconnects. A login that expired without the platform reporting it, as on Douyin, does not show this badge.

A connection that stops responding without closing is noticed within 1 to 3 minutes, depending on the platform. This does not work on SOOP, where such a connection is only replaced once the network reports it as closed.

## What a chat file contains {#chat-file}

Chat files use Bilibili's danmu XML format, so players and converters built for that format can open them. Super chats, gifts and guard purchases (上舰) are saved as `<sc>`, `<gift>` and `<guard>`, the same element names other recorders of that format write.

Opening a chat file from a recording's page lists its messages, gifts, guard purchases and super chats. Paid ones show their total in yuan, marked with `≈` when it is an [estimate](#gift-prices).

New XML files filter invalid characters; existing files are not repaired automatically.

### Gift prices {#gift-prices}

Each `<gift>` and `<guard>` has the price of one gift. Multiply it by `giftcount` (`count` on `<guard>`) for the total.

| Attribute | Meaning |
|-----------|---------|
| `price` | Price in thousandths of a yuan (CNY), the unit danmu players and converters expect. `0` when the gift is free or its price is unknown |
| `coins`, `coin` | Exact price in the platform's own currency, for example `coins="500" coin="bigo_diamond"`. Left out when the price is unknown |

With `price`, **Minimum Gift Price (CNY)** in **Chat to subtitles** works for gifts from every platform in this table. Any minimum above 0 also hides gifts with a `price` of `0`. The same minimum applies to super chats and guard purchases; the `price` of an `<sc>` is in yuan.

| `coin` | `price` of one coin | Based on |
|--------|---------------------|----------|
| `bilibili_gold` (金瓜子) | `1` | 1000 per yuan |
| `bilibili_silver` (银瓜子) | `0` | Free, earned by watching |
| `douyin_diamond` (抖币) | `100` | 10 per yuan |
| `douyu_fin_cent` (0.01 鱼翅) | `10` | 1 fin (鱼翅) per yuan |
| `huya_coin_cent` (0.01 虎牙币) | `10` | 1 虎牙币 per yuan |
| `redbook_coin` (薯币) | `100` | 10 per yuan |
| `tiktok_coin` | `75` | Estimate, about US$0.01 each |
| `bigo_diamond` | `140` | Estimate, about US$0.02 each |
| `twitch_bit` | `100` | Estimate, US$1.40 for 100 |
| `soop_balloon` (별풍선) | `550` | Estimate, ₩110 each |

The estimates do not follow exchange rates or discounts, so the same gift has the same `price` in every recording. Use `coins` when you need the exact amount. Twitch subscriptions are the exception: their `coins` are an [estimate in Bits](../platforms/twitch.md). Gifts from a Douyu viewer's backpack, such as free fan glow sticks, and SOOP gifts other than balloons are saved without a price.
