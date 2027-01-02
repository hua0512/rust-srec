# Release Notes

## `unreleased`

## Recording and recovery

- Fixed HLS recordings, such as those from Bilibili, failing when the platform moves a live stream to another server, partway through or as the recording starts. Recordings now continue from the new server without repeating footage or downloading it twice.

## Desktop app

- **Damaged or changed app files:** On Windows and macOS, the desktop app now stops if its program archive fails a check while loading, which can happen before a window opens. Install the app again if that happens; your settings and recordings are kept. See [Desktop app](https://docs.srec.rs/en/getting-started/installation#desktop-app).
- **Missing Videos folder:** Fixed the Windows desktop app staying invisible after a start when the **Videos** folder of your Windows account does not exist, for example because it was moved to a drive that is no longer connected. A new installation then suggests a folder inside the app's data folder for recordings.

## Recording and recovery

- Fixed BIGO native logins being rejected on every server and 1080p broadcasts being capped at 720p during original stream recording. rust-srec now selects a viewer session eligible for 1080p, requests the original quality on connect and falls back to BIGO's visitor sign-in when the website refuses guest ticket requests.
