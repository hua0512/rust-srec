## rust-srec v0.9.4

This release makes post-processing workflows easier to build and check, merges chat together with the video, lets you choose what an account is used for and records Twitch subscriptions in chat. It also fixes uploads that left files out, Bilibili recordings that broke off after about an hour and being signed out on every device.

### Highlights
- **Workflows** — simulate a workflow anywhere before you save it, choose which files reach the next stage, let steps you can do without fail, and get warnings about missing settings and files that would be overwritten or deleted too early.
- **Merged chat** — **Merge** joins the chat and gifts of the parts into one file that fits the merged video.
- **Accounts** — choose what an account is used for, for example only for chat.
- **Twitch chat** — subscriptions and gifted subscriptions are recorded as gifts with their tier and an estimated price.
- **Desktop app** — uses less memory while it records in the tray.
- **Recording** — Bilibili HLS recordings go on when the stream address expires, a failing server is no longer tried again under another CDN name, and the log says why a recording failed or arrives slowly.
- **Uploads** — **Upload** with Rclone no longer reports success when it left files out. If you delete recordings after uploading them, check that your earlier uploads are complete.
- **Sign-in** — a dropped connection while the sign-in is being renewed no longer signs you out on every device.

### Review before upgrading
- **Back up the database.** The first start upgrades it, and older versions cannot open it afterwards.
- **Built-in Archive to Cloud workflow.** If you have not edited it, it now deletes each recording after compressing it, as it was meant to. To keep your recordings, turn off **Remove Input on Success** on its first step after the upgrade.
- **Chat files after Merge.** Later steps receive one merged chat file instead of one per part. Turn off **Merge Chat Files** on the step to keep them separate.
- **CDN lists.** Entries in **Blacklisted CDNs** and **Preferred CDNs** now match only the CDN name or the server's host name.
- **Segment Retries.** The mesio engine now requests a failing segment only as often as this setting allows. Raise it if recordings start to skip segments.
- **Desktop app before v0.9.3 with a server that has sign-in turned off.** Update the app together with the server.

Full release notes: https://docs.srec.rs/en/release-notes/v0.9.4 · 中文版：https://docs.srec.rs/zh/release-notes/v0.9.4
