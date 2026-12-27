# Release Notes

## `unreleased`

## Before you upgrade

- **Desktop app before v0.9.3 with a server that has sign-in turned off:** Update the app together with the server, which otherwise refuses the older app. See [Network](https://docs.srec.rs/en/reference/environment#network).

## New features

- **Less memory while the desktop app records in the tray:** After 5 minutes in the tray or the macOS menu bar, the app now unloads its window to free the memory of the page. Recordings, notifications and downloads go on, and opening the window brings you back to the page you left. The app keeps the window while something is playing, being saved or not saved yet. To keep it loaded all the time, turn off **Save memory in the tray** (**Save memory in the menu bar** on macOS) under **Settings → Desktop**. See [Desktop app](https://docs.srec.rs/en/getting-started/installation#desktop-app).

## Recording and recovery

- Fixed HLS recordings of Bilibili with the mesio engine breaking off about an hour in, when the stream address from Bilibili expires. The recording now switches to a fresh address beforehand and continues in the same file.
- Fixed **Blacklisted CDNs** and **Preferred CDNs** matching random characters elsewhere in a stream address, so that an entry such as `26` could exclude a healthy server. Entries now match only the CDN name or the server's host name. See [Stream selection](https://docs.srec.rs/en/reference/configuration-overrides#stream-selection-merged-by-streamselectionconfig-merge).
- When a server fails, the next attempt no longer goes back to it under another CDN name, as could happen on Douyu, while a CDN with a server of its own is left.
- CDNs are no longer held back for problems that are not theirs. A quality that the platform refuses on every CDN, such as Bilibili's original quality without a login, no longer counts against them, and neither does a recording that breaks off while the platform cannot be reached either.
- FLV recordings with the mesio engine now find out why video arrives slowly. They briefly compare the CDN with another one and write to the log whether the CDN is at fault, so that you know when an entry in **Blacklisted CDNs** would help. See [Finding a slow CDN](https://docs.srec.rs/en/concepts/engines#slow-cdn).
- Fixed FLV recordings with the mesio engine pausing for about 10 seconds when a slow CDN closes the connection. The recording now continues at once in a new file, from another CDN if the platform offers one.

## Workflows and file processing

- Fixed finished CloudDrive2 uploads occasionally being reported as skipped, which kept the local file even with **Delete local files after upload** turned on.

## Web interface

- Fixed streamer cards showing the wrong platform when the channel name contains the name of another one, such as a Picarto channel called `huyafan` appearing as Huya.
