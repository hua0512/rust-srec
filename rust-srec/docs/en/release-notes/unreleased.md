# Release Notes

## `unreleased`

## Before you upgrade

- **Desktop app before v0.9.3 with a server that has sign-in turned off:** Update the app together with the server, which otherwise refuses the older app. See [Network](https://docs.srec.rs/en/reference/environment#network).

## New features

- **Less memory while the desktop app records in the tray:** After 5 minutes in the tray or the macOS menu bar, the app now unloads its window to free the memory of the page. Recordings, notifications and downloads go on, and opening the window brings you back to the page you left. The app keeps the window while something is playing, being saved or not saved yet. To keep it loaded all the time, turn off **Save memory in the tray** (**Save memory in the menu bar** on macOS) under **Settings → Desktop**. See [Desktop app](https://docs.srec.rs/en/getting-started/installation#desktop-app).

## Recording and recovery

- Fixed HLS recordings of Bilibili with the mesio engine breaking off about an hour in, when the stream address from Bilibili expires. The recording now switches to a fresh address beforehand and continues in the same file.
- Recordings that receive a stream clearly slower than real time for 3 minutes now move to another CDN when the platform offers one, instead of falling further behind until the broadcast ends. This starts a new file in the same recording.
- Fixed **Blacklisted CDNs** and **Preferred CDNs** matching random characters elsewhere in a stream address, so that an entry such as `26` could exclude a healthy server. Entries now match only the CDN name or the server's host name. See [Stream selection](https://docs.srec.rs/en/reference/configuration-overrides#stream-selection-merged-by-streamselectionconfig-merge).

## Workflows and file processing

- Fixed finished CloudDrive2 uploads occasionally being reported as skipped, which kept the local file even with **Delete local files after upload** turned on.

## Web interface

- Fixed streamer cards showing the wrong platform when the channel name contains the name of another one, such as a Picarto channel called `huyafan` appearing as Huya.
