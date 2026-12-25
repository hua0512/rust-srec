# Direct FLV & M3U8 Downloads

Use **Download a link** to save a live or on-demand (VOD) FLV or HLS (M3U8) stream once without creating a continuously monitored streamer. Direct downloads use the same recording engines, proxy routing, and post-processing workflows as monitored recordings, and you can also preview and start them directly from **Watch a stream**.

## Start a download

1. Open **Tools → Download a link** in the sidebar.
2. Paste an `http://` or `https://` stream URL into the **Stream URL** bar at the top of the page.
3. Click **Probe** if you want to check the stream before starting. Probing inspects the response to identify FLV or HLS (including extensionless URLs), reports whether an HLS stream is **Live** or **VOD**, suggests a default name, and lists individual quality variants for multi-variant M3U8 master playlists so you can pick a specific rendition or keep **Auto (Best)**.
4. Click **Options** to adjust headers, proxy, engine, output, or workflow settings if needed, then press Enter or click **Start Download**.

To queue multiple streams with shared format, header, proxy, and output settings, click **Batch URLs** in the header and enter up to 50 URLs (one per line; blank lines and `#` comments are ignored), then click **Start Batch**.

## Stream format and extensionless URLs {#stream-format}

By default, **Stream Format** is set to **Auto-detect**:

- URLs ending in `.flv` or `.m3u8` / `.m3u` start downloading immediately without an extra probe request, which avoids consuming single-use signed CDN tokens.
- URLs without a recognised file extension are probed automatically by content type and magic bytes (`FLV` header or `#EXTM3U` playlist) before downloading.
- If a server hides the format behind an unusual URL or content type, select **FLV** or **HLS (M3U8)** explicitly to skip probing and force that protocol.

## Custom headers and proxy {#headers-and-proxy}

Expand **Headers & Proxy** when a CDN checks request headers or requires a proxy:

- Enter **Referer**, **User-Agent**, **Cookie**, or any **Additional Headers** required by the upstream server.
- Stored header values are never shown again after submission; the download card displays only the header names so sensitive cookies and tokens stay private.
- Under **Proxy**, keep **Inherit** to follow your global **Default proxy**, or choose **Direct**, **System proxy**, or a saved proxy. See [Saved proxies](../concepts/configuration.md#saved-proxies).

## Engine, output, and post-processing {#engine-and-output}

Expand **Engine, Output & Workflow** to customise how the stream is saved and processed:

- **Download Engine**: Uses **Default (Mesio)** unless you select a specific Mesio or FFmpeg engine configured under **Settings → Engines**. Streamlink engines are not used for direct downloads.
- **Output Folder (Optional)** and **Filename (Optional)**: Leave empty to write into your global **Output Folder** using a timestamped filename derived from the download name.
- **Output Format**: Available when an FFmpeg engine is selected; leave on **Automatic (match stream)** or choose a container such as `FLV`, `TS`, `MP4`, or `MKV`. Mesio always writes the native stream container (use a post-processing workflow to remux to MP4 or MKV).
- **Max Segment Duration (seconds)** and **Max Segment Size (MB)**: Set to `0` (default) to keep the recording in a single file, or set a limit to split long live streams automatically.
- **Post-processing Workflow (Optional)**: Select a workflow from **Post-processing → Workflows** to run automatically after the download completes (for example converting FLV/TS to MP4 or uploading to cloud storage).

## Manage active and finished downloads {#manage-downloads}

Live download speed, transferred size, duration, and completed file counts stream in real time on each card:

- **Stop**: Cleanly stops an active live or VOD download and finalises any media already written to disk.
- **Retry**: Restarts a **Failed** or **Cancelled** download. You can replace an expired **Stream URL**, change the format, **Proxy**, or engine, and choose whether to **Keep saved headers**, **Replace all saved headers**, or **Clear saved headers**.
- **Play**: Plays completed recordings directly in the built-in player (in a desktop app that records on your computer, you can also open the file in an external player).
- **Save** / **Show**: Downloads the file in your browser, or opens its folder on disk in a desktop app that records on your computer. A desktop app connected to a remote server saves the file to your **Downloads** folder.
- **Delete**: Removes a finished, failed, or cancelled entry from history. Turn on **Also delete files on disk** to permanently delete its saved output files at the same time.

If rust-srec restarts while a direct download is still running, that entry is marked **Failed** on startup so you can retry it with a fresh URL if needed.

## Play and download from Watch a stream {#player-integration}

**Watch a stream** accepts direct FLV and M3U8 URLs alongside supported streaming platforms:

1. Click **Add Stream**, paste the FLV or M3U8 URL, and expand **Advanced Options** if you need to force **Stream Format** or add **Referer**, **User-Agent**, or custom headers.
2. When playing a direct FLV or HLS stream, click the **Download stream** button in the player card header to hand the active stream URL and its request headers straight to **Download a link**.

To probe, download, or play direct streams hosted on a local network or loopback address, turn on **Allow private stream proxy targets** under **Settings → Global**.
