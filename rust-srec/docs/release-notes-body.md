## rust-srec v0.9.3

This release brings a new desktop app, a simpler menu, a page for every streamer and HEVC playback in every browser. Chat recordings now include gifts and their prices on more platforms, recordings switch between CDNs without losing quality, and many recording, post-processing and settings problems are fixed.

### Highlights
- **New desktop app** — pages and videos work the same on Windows, macOS and Linux, the recorder restarts by itself if it stops unexpectedly, and the desktop pages are rebuilt.
- **HEVC in every browser** — HEVC recordings and live FLV streams are converted to H.264 while you watch when the browser cannot decode them.
- **Simpler web interface** — a shorter menu with clearer names, streamers grouped by what needs attention, a page for every streamer and adding a streamer from a link alone.
- **Chat recordings** — gifts from Douyin, Douyu, Huya and Redbook, gift prices on more platforms, and **Highlights** and **Top Catchphrases** that jump to the moment in the video.
- **Recording** — automatic switching between CDNs at the same quality, Bigo batch detection without an account, category filters, and fixes for Twitcasting, SOOP, Bilibili, TikTok, Bigo and FLV files with late audio.
- **Post-processing** — a **Create STRM** action for media servers, and fixes for **Merge**, the **Setup wizard** and uploads of videos with burned-in chat.

### Review before upgrading
- **Back up the database.** The first start upgrades it, and older versions cannot open it afterwards.
- **Desktop app.** Install it over the old version; recordings, settings and the database stay. Quit the app first on Windows, because this update can still cut off running recordings. It needs macOS 13 or Windows 10 or later.
- **Desktop app with a server that has sign-in turned off.** Upgrade the server together with the app, or add `app://rust-srec` to its `API_CORS_ORIGINS`.
- **Stream ended steps.** They now also receive the files made under **Part + chat ready**. Check uploads, moves and custom commands there if you use both stages.
- **Chat word frequency.** The word-frequency settings are removed and cleaned up automatically, in favour of **Top Catchphrases** and **Highlights**.
- **SOOP.** Streamers that stopped with **Fatal error** because of the wrong region lock must be enabled again on **Streamers**.

Full release notes: https://docs.srec.rs/en/release-notes/v0.9.3 · 中文版：https://docs.srec.rs/zh/release-notes/v0.9.3
