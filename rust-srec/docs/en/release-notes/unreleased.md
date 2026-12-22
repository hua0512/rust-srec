# Release Notes

## `unreleased`

## Before you upgrade

- **Removed danmu word-frequency settings:** Word frequency counting, CJK word segmentation, ignored words and the `top_words`, `word_capacity` and `extra_stop_words` settings have been removed in favour of normalised catchphrases and peak highlights. Upgrading automatically cleans up the removed settings from saved global, platform, template and streamer configurations. Existing sessions retain their totals, activity timeline, top chatters and gift rankings, while new recordings populate **Top Catchphrases** and **Highlights**. See [New features](#new-features) and [Danmu Statistics](https://docs.srec.rs/en/reference/settings#danmu-statistics).

## New features

- **Danmu highlights, catchphrases and click-to-seek playback:** Session **Danmu Statistics** replaces word frequency with **Top Catchphrases** and automatically detected **Highlights** marked on the activity timeline (including gift surges). Clicking any highlight, timeline marker or chapter chip inside the video player jumps straight to that moment in the recording with a short lead-in. Configure limits with **Highlights to keep** and **Catchphrases to keep** under **Danmu Statistics**. See [Danmu Statistics](https://docs.srec.rs/en/reference/settings#danmu-statistics).
- **Douyu mixed streams and longer Wangsu sessions:** Douyu recordings now prefer the mixed PK stream during joint broadcasts and automatically keep Wangsu connections open past the 5-minute guest timeout, falling back to the original stream URL if the CDN refuses the override. See [Douyu](https://docs.srec.rs/en/platforms/douyu).
- **Douyin gifts in danmu recordings:** Gifts are now saved with their count and price, and appear in the **Danmu Statistics** gift rankings and highlights. Douyin sends gifts only to signed-in viewers, so select an account profile with login cookies. See [Douyin gifts](https://docs.srec.rs/en/platforms/douyin#gifts).
- **Automatic multi-CDN failover without quality downgrade:** Recordings on multi-CDN platforms (such as Bilibili, Douyin, Huya, Douyu and Redbook) now fail over automatically across backup CDNs at the same quality when a source fails to start or disconnects. Degraded CDNs enter a temporary per-streamer cooldown so retries switch straight to healthy mirrors without lowering stream quality or affecting other streamers.
- **Chat connection status and notifications:** When a recording loses its chat connection, the streamer card now shows **Chat reconnecting** until chat works again. The new **Chat disconnected** notification is sent once chat has been down for 5 minutes, followed by **Chat reconnected** when it returns. See [Record chat and view statistics](https://docs.srec.rs/en/guides/danmu#understand-live-and-interrupted-sessions).

## Recording and recovery

- Fixed Douyu web-mode and audio-only recordings failing with a timestamp error on servers whose system clock is out of sync with Douyu. Web playback requests now adjust their signing clock from Douyu's server time automatically.
- Fixed Weibo QR-login accounts never renewing after Weibo signed them out: account checks failed with an unexpected response instead of detecting the sign-out, so the account stayed marked as valid. Signed-out accounts now renew automatically, and an account that can no longer renew is marked invalid with a request for a new QR login instead of being retried.
- Fixed FLV recordings playing without sound in FFmpeg-based players, and losing their audio when remuxed or merged, when a stream's AAC audio starts well after its video. Recordings made with the mesio engine now also correct FLV headers that list the wrong audio and video tracks, so players and post-processing find tracks the source did not announce.
- Fixed **Merge** losing the audio or producing damaged video or audio, while reporting success, when the parts of a recording do not fit together, for example when only later parts have audio or the codec changed during the stream. Such parts are now kept separately, even when source files are set to be deleted, and the job log names the reason. See [Merge](https://docs.srec.rs/en/reference/processors#merge-merge).
- Fixed Bigo recordings losing several seconds of video whenever only the sound stopped arriving. The sound now reconnects on its own while the video keeps recording, and when the whole stream drops, the first reconnect starts at once instead of after 2 seconds. See [Bigo](https://docs.srec.rs/en/platforms/bigo#recording).
- Fixed Douyin chat messages going missing from danmu recordings, with no error shown, when Douyin sends unrelated details of a message in an unexpected format.
- Fixed TikTok danmu recordings leaving out large animated gifts, and combos still running when the connection or the recording ended. The last few chat messages are also no longer repeated each time the chat connection is restored. One combo can now appear as several gifts that add up to its total. See [TikTok](https://docs.srec.rs/en/platforms/tiktok).
- Fixed Twitch cheers losing their message and amount in danmu recordings and missing from live chat. The message is now recorded as chat and the Bits as a gift, which also counts in the **Danmu Statistics** gift rankings. See [Twitch](https://docs.srec.rs/en/platforms/twitch).
- Fixed Bigo gifts appearing under a number instead of their name in danmu recordings and gift rankings, and gifts to the other host of a PK counting for the recorded streamer. See [Bigo](https://docs.srec.rs/en/platforms/bigo#danmaku).
- Fixed Twitcasting recordings with the mesio engine and live previews in the browser failing because the server refused every video segment. Channels whose user ID starts with a prefix such as `c:` or `g:` are now recognised, accounts that have never broadcast show as offline instead of failing the check, and the loading screen at the start of a broadcast is left out of the recording. See [Twitcasting](https://docs.srec.rs/en/platforms/others#twitcasting).
- Fixed recordings silently missing chat after the chat connection stopped responding without closing. rust-srec now notices this within 1 to 3 minutes and reconnects, on every platform with chat except SOOP and Twitcasting.

## Web interface

- Fixed the recording player dialog on **Sessions** opening too narrow, hiding its close button and clipping player controls in shorter browser windows. The dialog now opens at full player width with a visible close button and fits the video frame inside shorter windows.
