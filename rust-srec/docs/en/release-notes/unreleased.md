# Release Notes

## `unreleased`

## New features

- **Less memory while the desktop app records in the tray:** After 5 minutes in the tray or the macOS menu bar, the app now unloads its window to free the memory of the page. Recordings, notifications and downloads go on, and opening the window brings you back to the page you left. The app keeps the window while something is playing, being saved or not saved yet. To keep it loaded all the time, turn off **Save memory in the tray** (**Save memory in the menu bar** on macOS) under **Settings → Desktop**. See [Desktop app](https://docs.srec.rs/en/getting-started/installation#desktop-app).

## Web interface

- Fixed streamer cards showing the wrong platform when the channel name contains the name of another one, such as a Picarto channel called `huyafan` appearing as Huya.
