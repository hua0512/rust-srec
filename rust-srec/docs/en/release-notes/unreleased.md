# Release Notes

## `unreleased`

## Before you upgrade

- **Desktop app before v0.9.3 with a server that has sign-in turned off:** Update the app together with the server, which otherwise refuses the older app. See [Network](https://docs.srec.rs/en/reference/environment#network).

## New features

- **Less memory while the desktop app records in the tray:** After 5 minutes in the tray or the macOS menu bar, the app now unloads its window to free the memory of the page. Recordings, notifications and downloads go on, and opening the window brings you back to the page you left. The app keeps the window while something is playing, being saved or not saved yet. To keep it loaded all the time, turn off **Save memory in the tray** (**Save memory in the menu bar** on macOS) under **Settings → Desktop**. See [Desktop app](https://docs.srec.rs/en/getting-started/installation#desktop-app).

## Workflows and file processing

- Fixed finished CloudDrive2 uploads occasionally being reported as skipped, which kept the local file even with **Delete local files after upload** turned on.

## Web interface

- Fixed streamer cards showing the wrong platform when the channel name contains the name of another one, such as a Picarto channel called `huyafan` appearing as Huya.
