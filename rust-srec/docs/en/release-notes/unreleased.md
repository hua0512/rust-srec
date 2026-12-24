# Release Notes

## `unreleased`

## Before you upgrade

- **Removed chat word-frequency settings:** Word frequency counting, CJK word segmentation, ignored words and the `top_words`, `word_capacity` and `extra_stop_words` settings have been removed in favour of normalised catchphrases and peak highlights. Upgrading automatically cleans up the removed settings from saved global, platform, template and streamer configurations. Existing recordings retain their totals, activity timeline, top chatters and gift rankings, while new recordings populate **Top Catchphrases** and **Highlights**. See [New features](#new-features) and [Chat Statistics](https://docs.srec.rs/en/reference/settings#danmu-statistics).
- **Burned videos under Stream ended:** Steps under **Stream ended** now also receive the files made under **Part + chat ready**, such as burned videos and subtitles. If you use both stages, check the uploads, moves and custom commands under **Stream ended** before the next recording. **Delete** keeps these files unless you turn on **Also delete files made under Part + chat ready** for that step. See [When the stream ends](https://docs.srec.rs/en/concepts/pipeline#_3-session-complete-pipeline).

## New features

- **Simpler menu and clearer names:** The menu is down to **Home**, **Streamers**, **Recordings**, **Activity** and **Post-processing**, with **Watch a stream** and **Download a link** under **Tools** and **Settings** at the bottom, which now also holds **Notifications** and **System Health**. Sessions are now called recordings, danmu is called chat, and one run of post-processing is a job. Bookmarks keep working, and notifications use the new names too, so update any automation that looks for the old message text.
- **Streamers that need attention stand out:** **Streamers** now groups its cards into **Live now**, **Needs attention**, **Waiting** and **Disabled**. A card that needs attention says why nothing is being recorded and offers the next step, such as **Check now** or **Edit link**, and hovering over the badge of a live card shows the title of the stream. These groups replace the state filter and sorting by state.
- **A page for every streamer:** Select **Open** in the menu of a streamer card to see the current recording, any problem, the latest recordings, the check history and the settings in one place. Notifications now link to this page, and saving the settings keeps you on it.
- **Adding a streamer from a link alone:** Paste a channel link and select **Add streamer**: the name is filled in and every other setting keeps its default. **More settings** still lets you change them first. See [Make your first recording](https://docs.srec.rs/en/getting-started/first-recording).
- **Chat highlights, catchphrases and click-to-seek playback:** **Chat Statistics** of a recording replaces word frequency with **Top Catchphrases** and automatically detected **Highlights** marked on the activity timeline (including gift surges). Clicking any highlight, timeline marker or chapter chip inside the video player jumps straight to that moment in the recording with a short lead-in. Configure limits with **Highlights to keep** and **Catchphrases to keep** under **Chat Statistics**. See [Chat Statistics](https://docs.srec.rs/en/reference/settings#danmu-statistics).
- **Douyu mixed streams and longer Wangsu sessions:** Douyu recordings now prefer the mixed PK stream during joint broadcasts and automatically keep Wangsu connections open past the 5-minute guest timeout, falling back to the original stream URL if the CDN refuses the override. See [Douyu](https://docs.srec.rs/en/platforms/douyu).
- **Douyin gifts in chat recordings:** Gifts are now saved with their count and price, and appear in the **Chat Statistics** gift rankings and highlights. Douyin sends gifts only to signed-in viewers, so select an account profile with login cookies. See [Douyin gifts](https://docs.srec.rs/en/platforms/douyin#gifts).
- **Douyu gifts in chat recordings:** Gifts are now saved with their count and appear in the **Chat Statistics** gift rankings and highlights, with no account needed. Bought gifts also have their price; gifts from a viewer's backpack, such as free fan glow sticks, do not. See [Douyu](https://docs.srec.rs/en/platforms/douyu).
- **Huya gifts in chat recordings:** Gifts are now saved with their count and appear in the **Chat Statistics** gift rankings and highlights, with no account needed. Paid gifts also have their price. See [Huya](https://docs.srec.rs/en/platforms/huya).
- **Redbook chat and gifts:** Redbook streams now support live chat overlay, chat recording and **Chat Statistics**, with no account needed. Paid and free gifts are saved with their count and price in Redbook coins, and room-closed signals end the recording cleanly when **End Stream When Chat Closes** is enabled. See [Redbook](https://docs.srec.rs/en/platforms/others#redbook).
- **Gift prices in chat recordings:** Gifts from Bigo, TikTok, Twitch and SOOP (balloons) are now saved with their exact price in the platform's own currency and an estimate in yuan, so **Minimum Gift Price (CNY)** in **Chat to subtitles** also works for them. See [Gift prices](https://docs.srec.rs/en/guides/danmu#gift-prices).
- **Bilibili guard purchases in chat recordings:** Guard purchases (上舰) are now saved with the price paid, shown by **Chat to subtitles** and counted in the **Chat Statistics** gift rankings. See [What a chat file contains](https://docs.srec.rs/en/guides/danmu#chat-file).
- **Prices when viewing a chat file:** Opening a chat file from a recording's page now shows what each paid gift, guard purchase and super chat cost in yuan. Estimated amounts are marked with `≈`. See [Gift prices](https://docs.srec.rs/en/guides/danmu#gift-prices).
- **Gift senders ranked by spending:** **Top Gifters** in **Chat Statistics** now ranks viewers by what they spent instead of by how many gifts they sent, and includes the price of Bilibili super chats and guard purchases. Existing recordings are still ranked by the number of gifts. See [Configure the summary](https://docs.srec.rs/en/guides/danmu#configure-the-summary).
- **Automatic multi-CDN failover without quality downgrade:** Recordings on multi-CDN platforms (such as Bilibili, Douyin, Huya, Douyu and Redbook) now fail over automatically across backup CDNs at the same quality when a source fails to start or disconnects. Degraded CDNs enter a temporary per-streamer cooldown so retries switch straight to healthy mirrors without lowering stream quality or affecting other streamers.
- **Chat connection status and notifications:** When a recording loses its chat connection, the streamer card now shows **Chat reconnecting** until chat works again. The new **Chat disconnected** notification is sent once chat has been down for 5 minutes, followed by **Chat reconnected** when it returns. See [Record chat and view statistics](https://docs.srec.rs/en/guides/danmu#understand-live-and-interrupted-sessions).
- **Category filters in the web interface:** A streamer's filters can now include **Category**, which records only streams in the games or site sections you list. A stream matches when any one of its categories is listed. Filters created through the API must list each name separately instead of as one entry such as `A, B`. See [Category filters](https://docs.srec.rs/en/guides/schedules#category-filters).
- **Stream categories from more platforms:** Notifications and category filters now also work with the categories of AcFun, Douyu, Huya, Douyin and Picarto streams, and with Bilibili's own areas besides the tags of a room.
- **Stream start times and viewer counts:** A recording's page now also shows when the stream itself went live, which can be earlier than the start of the recording, for AcFun, Bilibili, Bigo (with **Batch Detection** enabled), Douyin, Douyu, Huya, PandaTV, SOOP, TikTok and Twitch. The bars of a streamer's check history show how many people were watching on AcFun, Bigo (with **Batch Detection** enabled), Douyin, PandaTV, Picarto, TikTok and Twitch. See [Start times and viewer counts](https://docs.srec.rs/en/platforms/#start-times-and-viewer-counts).
- **Create STRM post-processing action:** Writes a `.strm` link file for each recording, so a media server such as Jellyfin or Emby can play recordings you uploaded to cloud storage. It can also copy thumbnails and chat files next to the link, and sign links to an AList or OpenList server you connect. See [Create STRM](https://docs.srec.rs/en/reference/processors#strm).
- **Anonymous Bigo batch detection and configurable notification safety checks:** Turning on **Batch Detection** for Bigo now checks up to 500 streamers in a single request without an account once each streamer's first check has learned its BIGO account ID. Choosing a **Notification Account** layers instant live notifications on top—pausing routine offline checks between configurable batch **Safety Check Interval** probes (default 10 minutes) and automatically falling back to batch polling whenever notifications fail—and rust-srec now automatically tries to turn on the account's global live-notification setting on connect when it is off. See [Bigo Live](https://docs.srec.rs/en/platforms/bigo#live-notifications).

## Recording and recovery

- Fixed Douyu web-mode and audio-only recordings failing with a timestamp error on servers whose system clock is out of sync with Douyu. Web playback requests now adjust their signing clock from Douyu's server time automatically.
- Fixed Weibo QR-login accounts never renewing after Weibo signed them out: account checks failed with an unexpected response instead of detecting the sign-out, so the account stayed marked as valid. Signed-out accounts now renew automatically, and an account that can no longer renew is marked invalid with a request for a new QR login instead of being retried.
- Fixed FLV recordings playing without sound in FFmpeg-based players, and losing their audio when remuxed or merged, when a stream's AAC audio starts well after its video. Recordings made with the mesio engine now also correct FLV headers that list the wrong audio and video tracks, so players and post-processing find tracks the source did not announce.
- Fixed **Merge** losing the audio or producing damaged video or audio, while reporting success, when the parts of a recording do not fit together, for example when only later parts have audio or the codec changed during the stream. Such parts are now kept separately, even when source files are set to be deleted, and the job log names the reason. MP4 parts with different frame rates are now joined at the right speed. See [Merge](https://docs.srec.rs/en/reference/processors#merge-merge).
- Fixed HLS recordings continuing in the same file after the picture size changed when an H.264 or H.265 stream uses less common encoder options, and FLV recordings failing when the header of an H.265 stream contains unexpected values. Size changes in H.266 and Dolby Vision streams are now detected as well.
- Fixed Bigo recordings losing several seconds of video whenever only the sound stopped arriving. The sound now reconnects on its own while the video keeps recording, and when the whole stream drops, the first reconnect starts at once instead of after 2 seconds. See [Bigo](https://docs.srec.rs/en/platforms/bigo#recording).
- Fixed Bilibili chat recordings without an account losing most chat a few seconds after connecting. When Bilibili refuses the chat connection, rust-srec now reports the reason and tries again.
- Fixed Bilibili chat pinned to the top or bottom being saved as scrolling chat, free gifts being saved with a price, and viewers whose user ID is hidden being counted as one person in **Chat Statistics**.
- Fixed Bilibili super chats and gifts being saved too early or too late compared with the video and other chat when the clock of the recording computer is wrong.
- Fixed chat recordings differing from Bilibili's own XML files: they now begin with the same standard elements, and the sender's hash in `<d>` is hexadecimal instead of decimal. Scripts that read this hash need the same change. See [What a chat file contains](https://docs.srec.rs/en/guides/danmu#chat-file).
- Fixed Douyin chat messages going missing from chat recordings, with no error shown, when Douyin sends unrelated details of a message in an unexpected format.
- Fixed TikTok chat recordings leaving out large animated gifts, and combos still running when the connection or the recording ended. The last few chat messages are also no longer repeated each time the chat connection is restored. One combo can now appear as several gifts that add up to its total. See [TikTok](https://docs.srec.rs/en/platforms/tiktok).
- Fixed a small part of Huya chat going missing from chat recordings and live chat, and messages that Huya shows only in its chat panel, such as gift ranking announcements, being recorded as chat.
- Fixed Twitch cheers losing their message and amount in chat recordings and missing from live chat. The message is now recorded as chat and the Bits as a gift, which also counts in the **Chat Statistics** gift rankings. See [Twitch](https://docs.srec.rs/en/platforms/twitch).
- Fixed Bigo gifts appearing under a number instead of their name in chat recordings and gift rankings, and gifts to the other host of a PK counting for the recorded streamer. See [Bigo](https://docs.srec.rs/en/platforms/bigo#danmaku).
- Fixed Twitcasting recordings with the mesio engine and live previews in the browser failing because the server refused every video segment. Channels whose user ID starts with a prefix such as `c:` or `g:` are now recognised, accounts that have never broadcast show as offline instead of failing the check, and the loading screen at the start of a broadcast is left out of the recording. See [Twitcasting](https://docs.srec.rs/en/platforms/others#twitcasting).
- Fixed every SOOP channel being reported as region-locked, live or not, on connections that SOOP treats as covered by the EU's GDPR, for example from Germany. Monitoring of these streamers stopped with **Fatal error** and does not restart by itself: after upgrading, open **Attention** on **Streamers**, select the SOOP ones and choose **Enable**. See [SOOP](https://docs.srec.rs/en/platforms/soop).
- Fixed Twitch streams that the selected account may not watch, such as subscriber-only ones, failing with an unexplained error. The streamer now shows **Access restricted**, and rust-srec keeps checking. See [Twitch](https://docs.srec.rs/en/platforms/twitch).
- Fixed recordings silently missing chat after the chat connection stopped responding without closing. rust-srec now notices this within 1 to 3 minutes and reconnects, on every platform with chat except SOOP.
- Fixed notifications for AcFun, Douyu, Picarto and Twitch streams never including the cover image.
- Fixed streamers that do not exist failing with an unexplained error on Huya when **Extraction API Mode** is set to **MP**. They are now reported as not found.
- Fixed AcFun streamers being shown as offline when AcFun refused the check for another reason. The check now fails with the reason that AcFun gives, and failed checks on Bilibili, Twitch and Douyin (with **Force Mobile API** enabled) also include the platform's own explanation.
- Fixed size and duration limits with a decimal, such as 1.3 GB, being ignored for single streamers. They are now saved as whole bytes and seconds, and limits already saved with a decimal take effect.
- Fixed a **Stream Password** that was entered and cleared again still counting as a password on Bigo.
- Fixed Bigo live notifications failing to match the streamer that went live when BIGO's push payload included the notification account's own user ID alongside the broadcaster's, or named the broadcaster in another field, and carrying over the previous account's sign-out refresh cooldown, disconnect timer, last error and missed-notification count after switching the **Notification Account**.
- Fixed Bigo checks and live notifications not backing off or handling server kick notices cleanly when BIGO throttles requests with HTTP 412, pushes Linkd kick/overload notices, rejects login credentials, or hits follow limits. Checks now pause throttled routes and report the rate limit, and live notifications handle IM/global kicks, load shedding, banned/frozen accounts, follow-limit caps, and blocklist refusals without hammering BIGO.

## Workflows and file processing

- The Docker image now includes [rship v0.1.4](https://github.com/hua0512/rship/releases/tag/v0.1.4), which fixes errors in v0.1.3 that could make `sync` delete good files at the destination. If you imported remotes from rclone with v0.1.3 and your `rclone.conf` has sizes without a suffix, such as `chunk_size = 8192`, import them again with `rship config import-rclone --overwrite`.
- Fixed uploads, moves and merges under **Stream ended** leaving out the videos that **Part + chat ready** burned chat into. **Merge** now joins the burned video of each part and leaves the original in place. See [Merge](https://docs.srec.rs/en/reference/processors#merge-merge).
- Fixed the **Setup wizard** leaving the video out of uploads when you also chose a thumbnail or an audio file. Merging with the wizard or with **Merge into One MP4** now always produces an MP4, and combining it with a cloud backup uploads the merged video instead of its parts. Likewise, recipes that burn chat into the video now run before those that upload it. Deleting local files after an upload without a destination now uses the folder of the built-in upload preset; it failed with rship and uploaded to the top folder with Baidu Netdisk and Aliyun Drive.
- Fixed **You end up with** and the file types in the workflow **Graph** being wrong for some steps.
- Fixed deleting a step in the workflow **Graph** with the keyboard separating the steps around it, so that a later **Delete** could run before an upload had finished. Dragging steps in **List** now also changes the order in which they run, and steps that wait for each other in a loop can no longer be saved.
- Fixed saving a recipe or an action preset from a settings page also saving the unsaved settings behind it.
- Fixed a stage that you had switched off running its inherited steps again after you applied another recipe or chose **Detach**.
- Fixed unsaved changes to action presets and workflows being lost when the page refreshed its data in the background.
- Fixed the input paths of a new job changing while you type. Enter one path per line, so that paths can now contain commas.
- Fixed action presets that were created through the API with empty options being impossible to save in the web interface.
- Fixed **Remux** failing when an audio filter is set but the audio is copied. The filter now applies only when the audio is encoded.

## Configuration

- Fixed unsaved changes in global, platform, template and streamer settings being lost when the page refreshed its data in the background, and changes made while global settings were being saved being lost once they were. A failed refresh no longer replaces the page with an error either, and the page of a streamer now says why it could not be loaded.
- Fixed settings that could not be set back to inherited or default once they had a value, such as **Download Retry Policy**, **Chat Statistics**, **Download Engine**, **Output Format**, **Stream Password** and many platform options.
- Fixed a custom engine chosen as **Default Engine** being ignored, so that recordings used the built-in Mesio engine. Your choice takes effect after upgrading, renaming an engine no longer affects the settings that use it, and an engine in use can no longer be deleted. See [`download_engine`](https://docs.srec.rs/en/reference/configuration-overrides#download-engine).
- Fixed backups that could not be restored, or lost the chosen engine, when a platform, template or streamer uses a custom engine. The import result now also lists the settings that could not be restored. See [Backup and restore](https://docs.srec.rs/en/operations/backup-restore).
- Fixed platform options being saved without your changes while their JSON is invalid, and engines that could not be saved showing no reason. The JSON editor now also accepts `streamlink` settings.
- Fixed template pickers listing only the first 20 templates.
- Fixed switching an account pool between **Primary and backups** and **Round-robin pool** resetting its other options, and accounts refusing every change until the page was reloaded after rust-srec had renewed their login.

## Notifications

- Fixed **Manage Subscriptions** being able to erase the subscriptions of a channel when they had failed to load.
- Fixed **Live Polling** never asking the browser for permission and missing the first critical event, and **Web Push** showing as on after the server had stopped sending to the browser. If **Live Polling** now shows as off, turn it on again to grant the permission.
- Fixed critical events hidden by a filter being marked as seen, and a channel without a saved **Minimum Priority** changing which events it sends when another of its settings was saved.

## Authentication and API

- Fixed pages of signed-in users, which contain their access token, not being marked as private to shared caches such as a CDN. The username is also no longer written to the log on every session check.

## Web interface

- Fixed the recording player dialog on **Recordings** opening too narrow, hiding its close button and clipping player controls in shorter browser windows. The dialog now opens at full player width with a visible close button and fits the video frame inside shorter windows.
- Fixed recordings and downloads with `#` in their file name, usually from a stream title such as `Ranked #3`, having no play button in the web interface or the desktop app.
- Fixed the chat file viewer on **Recordings** cutting off its search box and filter button on phones when the file name is long, and the page behind it showing through the messages.
- Fixed AcFun streamers being shown without their profile picture.
- Fixed recordings, thumbnails, chat files and downloads failing on pages that had been open for about an hour. A download that fails now shows the reason instead of replacing the page or being saved as the file.
- Fixed pages not opening in a browser tab that stayed open while rust-srec was upgraded. The tab now reloads itself.
- Fixed search boxes dropping characters while you type and not searching while downloads are running.
- Fixed **Immersive Mode** in **Watch a stream** restarting every player, and the Escape key leaving it when it should only close a menu.
- Fixed **New Download** keeping the name of a stream after its link was changed, and links that failed in a batch disappearing without a reason. Downloads started from **Watch a stream** now also work for Huya.
- Fixed the settings of a filter being lost when its type was clicked again, and the hour timeline highlighting an hour that is not recorded.
- Fixed **Jobs** on a recording's page listing at most 20 jobs, and a recording that cannot be deleted not saying why.
- Fixed **Recent Recordings** staying empty while 20 or more recordings are running.
- Fixed the speeds of direct downloads freezing when the live connection is lost, durations being shown as `1m 60s` and long lists appearing seconds late.
- Fixed streamer cards showing outdated times in their tooltips, and batch actions reaching streamers of the previous filter while the new list was loading.
- Fixed the chosen language being forgotten after 30 days, and a theme change sometimes being undone.
- Fixed breadcrumbs linking to pages that do not exist or not being translated. On phones, the header now also shows the current page and a link to the one above it.
- Fixed hard-to-read text: the buttons of the default theme are a deeper orange, so their white labels stand out, and the small text on **Events**, **Jobs**, **Workflows**, **Action presets**, **Platforms** and **Files** is larger and has more contrast. **View Details** on a notification event no longer appears only on hover.
- Fixed platform cards cutting off the names of their settings. They now also show the interval that a platform inherits, such as `Default (60s)`.
- Fixed **Preferred Qualities** and similar fields showing a second box inside the field, and the tabs of a streamer filling much of the screen on phones.
- Fixed **Streamers** suggesting to change the filters when no streamer has been added yet.
- Fixed phone layouts where engine names on **Engines** were cut to a letter or two, **Copy** covered the filter text on **Logging**, and **Download a link** scrolled sideways.
- Fixed notification **Channels** being translated into Chinese as audio channels.

## Monitoring and maintenance

- Fixed the date range under **Log Files** closing after the first click, and the list stopping at 100 files. Logs are now listed and downloaded by day.

## Deployment and desktop

- Fixed configuration imports larger than 1 MB and operations that take longer than a minute failing in the frontend Docker image. When a proxy in front of rust-srec answers with an error page, its status is now shown instead of its HTML.
- Fixed the desktop app not showing whether and where a file was saved. Configuration exports, logs and recovery keys now go to your **Downloads** folder with a message that names the file, and so do recordings from a remote server.
- Fixed completed direct downloads not opening in an external player from the desktop app.
