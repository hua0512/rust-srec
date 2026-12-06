# Mesio CLI

![Rust](https://img.shields.io/badge/rust-2024-orange)

Mesio is a powerful command-line tool for downloading, processing, and repairing media streams and files, with support for **FLV (Flash Video)**, **HLS (HTTP Live Streaming)** and **MPEG-DASH**. It's part of the [rust-srec](https://github.com/hua0512/rust-srec) project, designed to handle common issues in media streams.

## Features

- **Multi-Protocol Support**: Download and process **FLV**, **HLS** and **MPEG-DASH** streams.
- **Stream Repair**: Fix common issues in FLV streams such as:
  - Timestamp anomalies
  - Out-of-order frames
  - Duration problems
  - Metadata inconsistencies
- **HLS Downloader**:
  - Concurrent segment downloads, multiplexed over HTTP/2 when the server supports it
  - Automatic retries for failed segments
  - Adaptive refresh intervals for live streams
- **MPEG-DASH Downloader**:
  - Live and on-demand manifests (MPD), including multi-Period presentations
  - Video and audio delivered as separate tracks are merged into one fragmented MP4
  - Video quality, audio quality and audio language selection
  - Configurable live start position (live edge or behind it)
- **DRM (CENC) Decryption**:
  - Native ISO/IEC 23001-7 decryption (`cenc`, `cbcs`, `cens`, `cbc1`) for MPEG-DASH and HLS fMP4 streams using user-supplied keys (`--key` / `--key-file`)
- **Pipe Output**: Stream data directly to stdout for integration with external tools like ffmpeg or mpv.
- **Advanced Proxy Support**: HTTP, HTTPS, and SOCKS5 proxies for all downloads.
- **File Segmentation**: Split output files by size or duration.
- **Lossless Cutting**: Start a new file on demand while recording, without re-encoding or reconnecting.
- **Customizable Output**: Use templates for file naming.
- **Progress Reporting**: Detailed progress bars for downloads and processing.
- **Keyframe Indexing**: Inject keyframe data into FLV files for better seeking.

## Installation

### From Source

To build and install from source, you need Rust and Cargo installed on your system.

```bash
# Clone the repository
git clone https://github.com/hua0512/rust-srec.git
cd rust-srec

# Build and install the mesio CLI tool
cargo build --locked --release -p mesio

# The binary will be available at
./target/release/mesio
```

### Pre-built Binaries

Check the [releases page](https://github.com/hua0512/rust-srec/releases) for pre-built binaries for your platform.

## Basic Usage

```bash
# Download an FLV stream from a URL
mesio --progress https://example.com/stream.flv

# Download an HLS stream from a URL
mesio --progress https://example.com/playlist.m3u8

# Download an MPEG-DASH stream from a URL
mesio --progress https://example.com/manifest.mpd

# Process an existing FLV file
mesio --progress --fix path/to/file.flv

# Download with custom output directory
mesio --progress -o downloads/ https://example.com/stream.flv

# Process multiple inputs (FLV, HLS, local files)
mesio --progress --fix file1.flv https://example.com/playlist.m3u8
```

## Protocol Detection

For URL inputs, the protocol is detected from the URL: a path ending in `.mpd` is MPEG-DASH,
`.m3u8`/`.m3u` (or a path or query mentioning a playlist) is HLS, and `.flv` is FLV. When a URL
does not reveal its protocol, choose it with `--protocol`:

```bash
mesio --protocol dash "https://example.com/live/stream?format=dash"
```

## Command-Line Options

### Input/Output Options

```text
REQUIRED:
  <INPUT>...                Path to media file(s), directory, or URL(s) to download

OPTIONS:
  -o, --output-dir <DIR>    Directory where processed files will be saved (default: ./fix)
  -n, --name <TEMPLATE>     Output file name template [default: %u%Y%m%d_%H%M%S_p%i]
  -O, --output-format <FORMAT>  Output format for downloaded content [default: file, values: file, stdout, stderr]
```

Name template placeholders: `%u` (unique identifier), `%Y` (year), `%m` (month), `%d` (day),
`%H` (hour), `%M` (minute), `%S` (second), `%i` (output index).

### Processing Options

```text
  -m, --max-size <SIZE>     Maximum size for output files (e.g., "4GB", "500MB"). Use 0 for unlimited.
  -d, --max-duration <DUR>  Maximum duration for output files (e.g., "30m", "1.5h"). Use 0 for unlimited.
  -b, --channel-size <SIZE> Channel size for internal processing channels [default: 64]
      --download-buffer <SIZE>  Buffer size for downloading in bytes [default: 65536]
      --fix                 Enable processing/fixing pipeline (by default streams are downloaded as raw data)
```

### Flv Processing Options

```text
  -k, --keyframe-index[=<BOOL>]       Inject keyframe index in metadata for better seeking; --keyframe-index=false disables it [default: true]
      --flv-stall-timeout <DURATION>  Fail an HTTP-FLV stream when no audio/video tag arrives for this long (e.g. 90s, 2m); 0 disables the watchdog [default: 90s]
```

### HLS Options

```text
      --hls-concurrency <NUM>                    Maximum number of concurrent segment downloads [default: 3]
      --hls-playlist-fetch-timeout <SEC>         Timeout for fetching the initial playlist in seconds [default: 15]
      --hls-playlist-min-refresh-interval <SEC>  Minimum interval for refreshing live playlists in seconds [default: 1]
      --hls-playlist-retries <NUM>               Number of retry attempts for failed playlist downloads [default: 5]
      --hls-retries <NUM>                        Number of retry attempts for failed segments [default: 3]
      --hls-segment-timeout <SEC>                Timeout for individual segment downloads in seconds [default: 10]
      --hls-max-stall <DURATION>                 Fail a live stream when no media arrives for this long (e.g. 60s, 2m); 0 disables the watchdog [default: 60s]
      --hls-segment-retry-deadline <DURATION>    Give up on a segment once it has been retried for this long, then skip it (0 = no cap) [default: 45s]
```

### DASH Options

```text
      --dash-video-quality <POLICY>     Video quality: highest, lowest, max-height=N, bandwidth=N [default: highest]
      --dash-audio-quality <POLICY>     Audio quality: highest, lowest, bandwidth=N [default: highest]
      --dash-audio-lang <LANG>          Preferred audio language (e.g. 'en', 'pt-BR'); any language when none matches
      --dash-no-audio                   Skip separate audio tracks (audio carried inside the video track is kept)
      --dash-no-video                   Record audio only
      --dash-concurrency <NUM>          Concurrent segment downloads per track [default: 5]
      --dash-manifest-timeout <SEC>     Timeout of each manifest (MPD) or segment index request in seconds [default: 15]
      --dash-min-refresh-interval <SEC> Minimum interval between live manifest refreshes in seconds [default: 1]
      --dash-manifest-retries <NUM>     Consecutive failed manifest refreshes tolerated, and segment index request retries [default: 5]
      --dash-segment-timeout <SEC>      Timeout for individual segment downloads in seconds [default: 10]
      --dash-retries <NUM>              Number of retry attempts for failed segments [default: 3]
      --dash-live-start <POLICY>        Live start: auto, edge, delay=SECONDS [default: auto]
```

- `max-height=N` picks the highest-bandwidth video at most `N` pixels tall (the smallest picture
  when none fits); `bandwidth=N` picks the bandwidth closest to `N` bits per second.
- `--dash-live-start auto` starts behind the live edge by the manifest's suggested presentation
  delay, or by three segments when it has none; `edge` starts at the newest segment; `delay=30`
  starts 30 seconds behind the edge. On-demand manifests always start at the beginning.
- `--dash-no-audio` and `--dash-no-video` cannot be combined.
- Network options (headers, parameters, proxy, timeouts, HTTP version) apply to DASH manifest and
  segment requests as they do to FLV and HLS.

### DRM Options

```text
      --key <KID:KEY>    DRM CENC decryption key (repeatable): 32-hex KID:KEY (UUID hyphens and 0x prefix allowed), *:KEY, or bare 32-hex KEY for DASH and HLS fMP4 streams
      --key-file <FILE>  Path to a text file with DRM CENC decryption keys (one KID:KEY, *:KEY, or KEY per line; '#' and '//' comments ignored)
```

Keys loaded from `--key` override matching KIDs from `--key-file`. Native CENC decryption supports `cenc`, `cbcs`, `cens`, and `cbc1` on MPEG-DASH and HLS fMP4 streams; key acquisition from DRM license servers (Widevine/FairPlay/PlayReady CDMs) and MPEG-TS `SAMPLE-AES` are not supported.

### Other Protocol Options

```text
      --protocol <PROTOCOL>  Protocol of URL inputs: auto, flv, hls, dash [default: auto]
```

### Network Options

```text
      --timeout <SECONDS>          Overall timeout in seconds for HTTP requests [default: 0]
      --connect-timeout <SECONDS>  Connection timeout in seconds [default: 30]
      --read-timeout <SECONDS>     Read timeout in seconds [default: 30]
      --write-timeout <SECONDS>    Write timeout in seconds [default: 30]
  -H, --header <HEADER>            Add custom HTTP header (can be used multiple times). Format: 'Name: Value'
  -p, --param <PARAM>              Add custom parameter to requests (can be used multiple times). Format: 'Name=Value'
  -4, --ipv4                       Force IPv4 for downloads
  -6, --ipv6                       Force IPv6 for downloads
      --http-version <VERSION>     HTTP version preference: auto, http2, http1 [default: auto]
      --http2-keepalive <SECONDS>  TCP keep-alive interval for HTTP/2 connections [default: 20]
```

### HTTP Version

- `auto` (default): negotiates HTTP/2 when an `https://` server offers it and no proxy is in use.
  System-proxy mode counts as a proxy, so this needs `--no-proxy`. Otherwise, and always for FLV,
  HTTP/1.1 is used.
- `http2`: HTTP/2 only (prior knowledge); fails against servers and `http://` URLs without HTTP/2.
- `http1`: HTTP/1.1 only.

With HTTP/2, concurrent HLS and DASH segment downloads share one connection.

### Proxy Options

```text
      --proxy <URL>              Proxy server URL (e.g., "http://proxy.example.com:8080")
      --proxy-type <TYPE>        Proxy type: http, https, socks5 [default: http]
      --proxy-user <USERNAME>    Username for proxy authentication
      --proxy-pass <PASSWORD>    Password for proxy authentication
      --use-system-proxy[=<BOOL>]  Use system proxy settings if no explicit proxy is configured; =false disables it [default: true]
      --no-proxy                 Disable all proxy settings for downloads
```

### Display Options

```text
  -P, --progress         Show progress bars for download and processing operations
  -v, --verbose          Enable detailed debug logging
      --disable-log-file Disable writing logs to mesio.log
  -h, --help             Print help
  -V, --version          Print version
```

## Examples

### Download with Size and Duration Limits

Split the output into multiple files, limiting each to 500MB and 30 minutes:

```bash
mesio --progress -m 500MB -d 30m https://example.com/stream.flv
```

### Download an HLS Stream with High Concurrency

Download an HLS stream using 8 concurrent segment downloads:

```bash
mesio --progress --hls-concurrency 8 https://example.com/playlist.m3u8
```

### Download an MPEG-DASH Stream

Record a live DASH stream at up to 720p with English audio, splitting files every 30 minutes:

```bash
mesio --progress --dash-video-quality max-height=720 --dash-audio-lang en -d 30m https://example.com/live/manifest.mpd
```

DASH output is a fragmented MP4 (`.m4s`) that players and ffmpeg read directly. Its limitations:

- DRM-protected streams require decryption keys via `--key` or `--key-file` (no built-in CDM license server acquisition).
- Only fragmented MP4 segments are supported; WebM segments are not.
- `SegmentTemplate` and `SegmentList` manifests are supported, live or finished. `SegmentBase`
  (one indexed file per Representation) is supported for finished presentations only.
- Subtitle and text tracks are not recorded.

### Download a DRM-Protected (CENC) Stream

Decrypt a DASH or HLS fMP4 stream using `KID:KEY` pairs (repeatable) or a key file:

```bash
# Supply one or more KID:KEY pairs on the command line
mesio --progress --key 101112131415161718191a1b1c1d1e1f:00112233445566778899aabbccddeeff https://example.com/manifest.mpd

# Or load keys from a text file (one KID:KEY per line)
mesio --progress --key-file keys.txt https://example.com/playlist.m3u8
```

### Stopping a Recording

Mesio stops gracefully, finishing and closing the current file, when:

- `q` or `Ctrl+C` is pressed in the terminal running it;
- a line consisting of `q` is read from stdin, when stdin is piped;
- it receives `SIGINT` or `SIGTERM` (for example from `kill`, `docker stop` or a service
  manager), or Ctrl+C or Ctrl+Break on Windows.

A graceful stop exits with status 0. A signal received while a stop is already under way,
including one started with `q`, exits at once with status 130 instead, and the current file
may be incomplete. Pressing `Ctrl+C` twice does the same.

### Splitting the Current File

While a live stream is being recorded to files, mesio can finish the current file and continue
in a new one without stopping the recording, reconnecting, or re-encoding. Request a cut by:

- pressing `s` in the terminal running mesio;
- writing a line consisting of `s` to its stdin, when stdin is piped;
- sending it `SIGUSR1` on Linux or macOS, for example `kill -USR1 <pid>`.

The cut waits for the next point where a file can start on its own:

- FLV: the next keyframe (the next audio packet for audio-only streams), once the stream's codec
  headers and some media have been recorded. The new file starts with the stream's header,
  metadata and codec headers.
- HLS and DASH: the next segment whose content starts independently, such as a TS segment that
  begins with a keyframe or an fMP4 fragment that begins with a sync sample. The new file starts
  with the initialization segment, for fMP4.

If no such point arrives within 30 seconds, the request expires, mesio logs why (no media, no
keyframe, or no independent segment arrived), and the recording continues in the same file. The
30 seconds limit finding the cut point, not finishing the file. Repeated requests while one is
waiting count as one. Mesio logs when the cut completes, with the finished file and the new one.

Cutting works for FLV, HLS and DASH URLs recorded to files, with or without `--fix`. It is not
available with `-O stdout`/`-O stderr`, which write one continuous stream, or for local files.
Where `-m`/`-d` limits apply, they count again from the cut. New files follow the `--name`
template; a template without `%i` gets a numeric suffix such as `-001`. Without `--fix`, FLV timestamps are
kept as the source sent them, so a file that starts after a cut starts at the stream's running
timestamp rather than at 0.

### Custom Output Names

Use a template for output filenames:

```bash
mesio --progress --name "stream_%Y%m%d_%H%M%S" https://example.com/stream.flv
```

### Using a Proxy

Download through an HTTP proxy:

```bash
mesio --progress --proxy "http://proxy.example.com:8080" --proxy-type http https://example.com/stream.flv
```

### Custom HTTP Headers

Add custom HTTP headers for the request:

```bash
mesio --progress -H "Referer: https://example.com" -H "User-Agent: Custom/1.0" https://example.com/stream.flv
```

### Process and Fix Existing FLV Files

Enable the processing pipeline to repair FLV files:

```bash
mesio --progress --fix file.flv
```

### Pipe Output to External Tools

Stream data directly to stdout for processing with external tools:

```bash
# Pipe FLV stream to ffmpeg for transcoding (Bash/Zsh)
mesio -O stdout https://example.com/stream.flv 2>/dev/null | ffmpeg -i pipe:0 -c:v libx264 output.mp4

# Pipe with --fix to apply timestamp repair before transcoding (Bash/Zsh)
mesio --fix -O stdout https://example.com/stream.flv 2>/dev/null | ffmpeg -i pipe:0 -c:v libx264 output.mp4

# Pipe HLS stream to mpv for playback (Bash/Zsh)
mesio -O stdout https://example.com/playlist.m3u8 2>/dev/null | mpv -

# Pipe to VLC (Bash/Zsh)
mesio -O stdout https://example.com/stream.flv 2>/dev/null | vlc -
```

```powershell
# PowerShell - Pipe FLV stream to ffmpeg
mesio -O stdout https://example.com/stream.flv 2>$null | ffmpeg -i pipe:0 -c:v libx264 output.mp4

# PowerShell - Pipe with --fix
mesio --fix -O stdout https://example.com/stream.flv 2>$null | ffmpeg -i pipe:0 -c:v libx264 output.mp4
```

#### Stderr Redirection

When using pipe output mode, mesio writes:

- **Binary media data** to **stdout** (piped to ffmpeg/mpv/etc.)
- **Log messages** to **stderr** (INFO, WARN, progress, etc.)

With `-O stderr`, the roles swap: media goes to stderr and log messages to stdout.

You must redirect stderr to prevent log messages from corrupting the binary stream:

| Shell | Discard stderr | Save to file |
|-------|----------------|--------------|
| PowerShell | `2>$null` | `2>mesio.log` |
| Bash/Zsh | `2>/dev/null` | `2>mesio.log` |
| CMD | `2>NUL` | `2>mesio.log` |

**Example with logging preserved:**

```bash
# PowerShell - save logs while piping to ffmpeg
mesio --fix -O stdout https://example.com/stream.flv 2>mesio.log | ffmpeg -i pipe:0 -y output.mp4

# Bash - save logs while piping to ffmpeg
mesio --fix -O stdout https://example.com/stream.flv 2>mesio.log | ffmpeg -i pipe:0 -y output.mp4
```

When using pipe output mode:

- Progress bars are automatically disabled to avoid corrupting the output stream
- All logging goes to the other stream: stderr with `-O stdout`, stdout with `-O stderr`
- The pipe closes automatically on segment boundaries (FLV headers, HLS and DASH discontinuities)
- Use `--fix` flag to enable FLV processing (timestamp repair, GOP sorting) before piping

## License

This project is part of the [rust-srec](https://github.com/hua0512/rust-srec) project and is licensed under the MIT OR Apache-2.0 license.

## Credits

Developed by [hua0512](https://github.com/hua0512).
