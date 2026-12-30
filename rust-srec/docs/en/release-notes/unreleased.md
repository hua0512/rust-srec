# Release Notes

## `unreleased`

## Before you upgrade

- **Desktop app before v0.9.3 with a server that has sign-in turned off:** Update the app together with the server, which otherwise refuses the older app. See [Network](https://docs.srec.rs/en/reference/environment#network).
- **Built-in Archive to Cloud workflow:** If you have not edited this workflow, it now deletes each recording after compressing it, also when you restore it from an older backup. Until now it left the recording in place, although it was meant to delete it. To keep your recordings, turn off **Remove Input on Success** on its first step after the upgrade, or duplicate the workflow beforehand and use the copy.

## New features

- **Choose when to use account credentials** at the platform level, in a template override for that platform or for one streamer. For example, you can [inherit an account and use it only for chat](https://docs.srec.rs/en/concepts/configuration#account-profiles-and-selection), keeping its credentials out of live checks, stream extraction, recording and playback requests. If that account cannot be used, the video still records and the streamer card shows **Chat signed out**.

- **Less memory while the desktop app records in the tray:** After 5 minutes in the tray or the macOS menu bar, the app now unloads its window to free the memory of the page. Recordings, notifications and downloads go on, and opening the window brings you back to the page you left. The app keeps the window while something is playing, being saved or not saved yet. To keep it loaded all the time, turn off **Save memory in the tray** (**Save memory in the menu bar** on macOS) under **Settings → Desktop**. See [Desktop app](https://docs.srec.rs/en/getting-started/installation#desktop-app).

- **Choose what reaches the next stage:** A post-processing stage passes on only the files of its last steps, so adding a thumbnail after a conversion kept the video from a later merge or upload. Turn on **Also send files to the next stage** on a step to pass its files on too. The editor now warns you when a video would be left behind and can turn the option on for you. See [What the next stage receives](https://docs.srec.rs/en/concepts/pipeline#what-the-next-stage-receives).
- **Merged videos come with their chat:** **Merge** now also joins the chat files of the parts, gifts included, into one file that fits the merged video. Later steps, such as an upload, receive this file instead of one per part, and the parts' own files stay on disk. The **Setup wizard** now makes subtitles for the merged video as well. To keep the chat separate, turn off **Merge Chat Files**. See [Merged chat](https://docs.srec.rs/en/reference/processors#merged-chat).
- **Steps that may fail:** Turn on **Continue if this step fails** for a step you can do without, such as a thumbnail, and the rest of the workflow runs even if it fails. See [Steps that may fail](https://docs.srec.rs/en/concepts/pipeline#steps-that-may-fail).
- **Simulate workflows anywhere:** **Simulate** replaces **Preview with last stream** and is now also available in the workflow editor and in global, platform and template settings. It works without a recording by using a sample stream, shows the files of every step, says which steps would fail and why, and tells you what you would end up with if another one does. See [Simulate before you save](https://docs.srec.rs/en/concepts/pipeline#preview-with-last-stream).
- **Twitch subscriptions in chat recordings:** Subscriptions, resubscriptions shared in chat and gifted subscriptions are now recorded as gifts with their tier and an estimated price, and count in the **Chat Statistics** gift rankings. What viewers write when they share a resubscription or watch streak, and announcements from moderators, are now recorded as chat and appear in live chat. See [Twitch](https://docs.srec.rs/en/platforms/twitch).

## Recording and recovery

- Reduced memory use while rust-srec is idle and after recordings finish, especially for recordings split into many parts.
- Prevented rust-srec from trying to recover finished recordings on restart when chat recording stopped after the video and no **Stream ended** workflow was set.
- Fixed failures in BIGO batch live checks, live notifications and original stream recording when one server refused a valid login. rust-srec now tries other servers and can request fresh addresses if the known ones fail.
- Fixed HLS recordings of Bilibili with the mesio engine breaking off about an hour in, when the stream address from Bilibili expires. The recording now switches to a fresh address beforehand and continues in the same file.
- Fixed **Blacklisted CDNs** and **Preferred CDNs** matching random characters elsewhere in a stream address, so that an entry such as `26` could exclude a healthy server. Entries now match only the CDN name or the server's host name. See [Stream selection](https://docs.srec.rs/en/reference/configuration-overrides#stream-selection-merged-by-streamselectionconfig-merge).
- When a server fails, the next attempt no longer goes back to it under another CDN name, as could happen on Douyu, while a CDN with a server of its own is left.
- CDNs are no longer held back for problems that are not theirs. A quality that the platform refuses on every CDN, such as Bilibili's original quality without a login, no longer counts against them, and neither does a recording that breaks off because the streamer went offline or while the platform cannot be reached either.
- When an HLS recording with the mesio engine fails, the log now says why, for example `HTTP 404 Not Found during playlist refresh`. Until now it only said that the details had been hidden to protect your account.
- Fixed the mesio engine requesting a failing HLS or DASH segment up to three times as often as **Segment Retries** allows. With the default of 3, it now sends at most 4 requests instead of 12 before skipping the segment. If your recordings now skip segments when a server briefly fails, raise this setting.
- FLV recordings with the mesio engine now find out why video arrives slowly. They briefly compare the CDN with another one and write to the log whether the CDN is at fault, so that you know when an entry in **Blacklisted CDNs** would help. See [Finding a slow CDN](https://docs.srec.rs/en/concepts/engines#slow-cdn).
- Fixed FLV recordings with the mesio engine pausing for about 10 seconds when a slow CDN closes the connection. The recording now continues at once in a new file, from another CDN if the platform offers one.
- Private Douyin rooms, which the streamer opened only to some viewers, now show **Access restricted** on the streamer card instead of *Offline*. An account that is allowed to watch can record them. See [Douyin](https://docs.srec.rs/en/platforms/douyin#authentication).
- **Access restricted** now says why a room that only some viewers can watch is not recorded: no account is selected, the account is not used for live checks, no selected account can be used, or the account cannot watch the room.

## Workflows and file processing

- Fixed **Upload** with Rclone reporting success although it had left files out, which could happen when it uploads several files at once. On Windows it left out files in different folders and names with characters such as `：` and `？`, and on every system names that start with `#` or `;`. If you delete recordings after uploading them, check that your uploads are complete.
- Rship uploads of several files now fail with an explanation when a name starts with `#` or `;`, which Rship cannot read from a list.
- Fixed finished CloudDrive2 uploads occasionally being reported as skipped, which kept the local file even with **Delete local files after upload** turned on.
- Fixed later stages failing after a workflow that had already deleted the original recording, for example when a thumbnail failed after **Remux and Clean**. They now use the converted file instead of looking for the deleted one. A file that one step of a stage deletes while another passes it on no longer makes the next stage fail either.
- Fixed the built-in **Upload (Rclone)** and **Upload and Delete** presets, which failed on every upload because their destination was not recognised. If you have not edited them, they now upload to a folder per streamer and date on the rclone remote called `remote`; change the destination if yours has another name.
- Fixed **Merge** joining every part twice when it runs after **Burn chat in** in the same stage. It now joins the version with the chat burned in.
- Fixed the **Archive** action replacing the archive of a video with that of its chat when both are archived on their own. The archive of the chat now keeps the file type in its name, as in `part.xml.zip`.
- Fixed the built-in **Custom FFmpeg** preset, which failed on every run, and the **Execute Command** preset, whose sample command could not run on Windows. Presets that you have edited are not changed.
- **Run command** has a new **Files to run on** option for commands that only suit some files. **Custom FFmpeg** uses it to convert videos and skip chat files, which FFmpeg cannot read.
- The **Burn Chat & Back Up to Cloud** recipe now also deletes the subtitle files it makes. If you already use this recipe, apply it again to get the change.
- Fixed **Embed metadata** writing placeholders such as `{title}` and `{streamer}` into the file instead of the values. The date tag of the built-in **Add Metadata** preset now holds the date of the stream.
- Fixed the built-in **Preview Gallery** workflow keeping only one of its four thumbnails. The new **File name suffix** of the **Thumbnail** action lets you make several thumbnails of one video in your own workflows too.
- The workflow editor now also warns you about settings that are missing or cannot be read, about two steps that would overwrite each other's files, about a **Burn chat in** step that does not wait for its subtitles, and about files that would be deleted although their upload failed or another step still needs them. See [Warnings while editing](https://docs.srec.rs/en/concepts/pipeline#editing-warnings).
- Prevented **Convert**, **Merge**, **Burn chat in** and **Embed metadata** from deleting a recording whose new file lacks part of it, for example because the recording is damaged. A step set to delete its source now compares the two files first, which takes about as long as reading both, and fails if content is missing. See [Check before the source is removed](https://docs.srec.rs/en/reference/processors#source-check).

## Web interface

- Fixed being signed out on every device when a connection dropped, or a tab was closed, just as the sign-in was being renewed. The app now recovers by itself if it reconnects within a minute; after that, only the affected browser or app has to sign in again. To sign out all devices when an old refresh token is reused, as before, set `REVOKE_ALL_ON_REFRESH_TOKEN_REUSE=true`. See [Refresh token rotation](https://docs.srec.rs/en/operations/security#refresh-token-rotation).
- The Docker Compose files now pass `REFRESH_TOKEN_REUSE_GRACE_SECS` and `REVOKE_ALL_ON_REFRESH_TOKEN_REUSE` on to the server. Until now, setting them in `.env` had no effect.
- A page left open now returns to the sign-in page within seconds when its session is ended from another device.
- Pages no longer hang for minutes when the server does not answer while the sign-in is being renewed, and an error from a reverse proxy at that moment no longer signs you out.
- Streamer pages open faster, because the settings are only loaded when you open them.
- Fixed streamer cards showing the wrong platform when the channel name contains the name of another one, such as a Picarto channel called `huyafan` appearing as Huya.
