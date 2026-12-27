# Recording engines {#engines}

Use Mesio for a first recording. Select FFmpeg when you need its container or codec compatibility, or Streamlink for its supported download behavior. FFmpeg and Streamlink must be installed on the backend host; the Docker image includes the supported tools.

Streamlink can also be an **extractor**, which resolves the stream URL before downloading. Extractor selection and download-engine selection are independent. See [engine and extractor settings](../reference/configuration-overrides.md#engine-and-extractor-selection).

## Engines Feature List {#_1-engines-feature-list}

|         Feature          |                Mesio                 |                 FFMPEG                  |               STREAMLINK                |
| :----------------------: | :-----------------------------------: | :-------------------------------------: | :-------------------------------------: |
|       FLV Download       |                  ✅                   |                   ✅                    |                   ✅                    |
|       HLS Download       |        ✅ <br/>(Multithreaded)        |                   ✅                    |         ✅ <br/>(Multithreaded)         |
|  MPEG-DASH Download   | ✅ <br/>(Multithreaded; separate video and audio merged into one file) |   Depends on the installed FFmpeg   |   Depends on the installed Streamlink   |
| Recording Duration Stats | ✅ <br/>(Raw data mode not supported) |                   ✅                    |                   ✅                    |
|  Download Bitrate Stats  |                  ✅                   | ✅ <br/>(-f segmentation not supported) | ✅ <br/>(-f segmentation not supported) |
|    Size Segmentation     | ✅ <br/>(Raw data mode not supported) | ✅ <br/>(-f segmentation not supported) | ✅ <br/>(-f segmentation not supported) |
|  Duration Segmentation   | ✅ <br/>(Raw data mode not supported) |                   ✅                    |                   ✅                    |
|     Download Format      |        FLV, M3U8, MPD, TS, M4S        |         Supports other formats          |         Supports other formats          |
|    FLV Consistency Fix   |           ✅ (Recommended)            |                   ❌                    |                   ❌                    |
|    HLS Consistency Fix   |           ✅ (Recommended)            |                   ❌                    |                   ❌                    |
|   DASH Consistency Fix   |           ✅ (Recommended)            |                   ❌                    |                   ❌                    |
|        CPU Usage         |                  Lowest               |                   Low                   |                   Low                   |
|       Memory Usage       |                  Lowest               |                   Low                   |                 Medium                  |

For Mesio, enable FLV, HLS and DASH Consistency Fix when you need their repair and segmentation features. They cannot recover media the source never delivered.

A Mesio engine's settings have one tab each for FLV, HLS and DASH, each starting with its consistency fix switch and the settings most recordings need. FFmpeg and Streamlink settings start with **Enable lossless cutting**. On every engine, the less common settings are grouped under **Advanced**. Each section, and each Mesio tab, shows how many of its settings differ from the default, or in a template override, how many the template sets, and **Restore defaults** (**Use engine settings** in a template) clears them for one section.

An empty field uses the default shown in it, and saving an engine stores only the settings you set, so engines follow later changes to the defaults. In a template's engine override, each setting can use the engine's setting (the field is left out), the default (`null`), or a custom value.

## FLV Consistency Fix {#_2-flv-consistency-fix}

When enabled, FLV items pass through one ordered repair chain before the writer. The chain preserves media payloads while fixing container-level structure:

<StreamRepairDemo />

| Concern | Pipeline behavior |
| --- | --- |
| Missing FLV header | Insert a valid header before the first tag |
| Video or audio format change | Start a new output file with the headers required for playback |
| Out-of-order video data | Reorder nearby tags while keeping memory use bounded |
| Timestamp jumps or regressions | Adjust timestamps to preserve playback continuity |
| Duplicate media tags or sequence headers | Filter them when the corresponding option is enabled |
| File size or duration limit | Rotate on a video keyframe, or on the next tag for audio-only output |
| FLV statistics and seek index | Update metadata before the file is closed |

Metadata updates do not rewrite the completed media data. If AAC audio starts after the video, a copy of the audio header is also placed in the metadata space so that players and FFmpeg find the track. If the available metadata space fills, the optional seek index is shortened instead. Filtered or encrypted script payloads are left unchanged.

### Loop Protection {#loop-protection}

When a source stalls, some CDNs replay the last few seconds of the stream, which leaves repeated footage in the recording. **Loop Protection** (`flv_fix.duplicate_tag_filtering`) removes these repeats. It is off by default.

When it is on, Mesio keeps a copy of recent audio and video packets and drops a new packet only when it exactly matches one of them: same bytes, same track, and same timestamp. Close or likely matches are always kept.

Mesio clears this history when the source reconnects or ends the stream, when the audio or video configuration changes, and at explicit stream discontinuities. It also clears it on any audio or video packet it cannot compare, such as encrypted, multitrack, or command packets, so Loop Protection does little on multitrack or encrypted streams. Sources that resend an unchanged configuration, for example before every group of frames, do not clear it.

Exact matching has one trade-off. If an encoder restarts without sending different stream headers and produces identical frames at identical timestamps, such as silence or a black screen, those frames are also removed.

**Offset Consistency Check** (`flv_fix.duplicate_tag_filter_config.enable_replay_offset_matching`) also catches replays whose timestamps have been shifted, which exact matching cannot. It is off by default and only takes effect while Loop Protection is on. After a large backward timestamp jump, Mesio briefly holds the next packets and compares them with the history. It removes the replay only if at least three different packets match in their original order with the same timestamp shift. Otherwise the held packets are written unchanged and a fresh history begins.

Both options are heuristics. To keep every packet the source sends, leave Loop Protection off.

Memory use per recording while Loop Protection is on:

- The history keeps a short fingerprint of each packet, not the packet itself, so it uses less than 2 MiB. It covers the most recent 8,192 packets or 16 MiB of stream data, whichever limit is reached first. A packet larger than the byte limit is written unchanged but clears the history.
- Offset Consistency Check holds up to another 1 MiB while it checks a possible replay.
- Nothing is allocated while Loop Protection is off.

The byte limit is `flv_fix.duplicate_tag_filter_config.window_capacity_bytes` (default `16777216`; `0` keeps no history). It limits how much of the stream the history covers, so lowering it does not save memory. It is under **Advanced → Loop protection** on the FLV tab.

## Finding a slow CDN (Mesio Exclusive) {#slow-cdn}

A server that sends video slower than it is broadcast causes no error. The recording just falls behind and can lose parts of the stream. The same happens when the streamer's own upload or your connection is slow, so the speed alone does not show the cause.

When an FLV recording has received less than 0.8 seconds of video per second for 30 seconds, Mesio opens the same quality from another CDN for about 18 seconds and compares the two. The recording continues as before, and Mesio only writes the result to the log:

| Log message | Meaning |
| --- | --- |
| `CDN sends video slower than it is broadcast, while another CDN keeps up` | The CDN is slow. If you see this often, add the name under `cdn` to **Blacklisted CDNs**. |
| `Video arrives slowly from two CDNs, so the broadcaster or this computer's connection is slow` | Another CDN would not help. |
| `Video arrived slowly for a while, but the CDN keeps up again` | The problem has passed. |

<Callout type="warning" title="Blacklisting the only CDN stops recording">

If every CDN that the platform offers for a stream is blacklisted, rust-srec treats the streamer as offline and records nothing. If a streamer may have no other CDN, add the CDNs that keep up to **Preferred CDNs** instead. That list only changes the order, so the slow CDN is still used when it is the only one.

</Callout>

A comparison downloads the stream a second time while it runs. Only one runs at a time, and each streamer is compared at most once every 10 minutes. Nothing is compared when the platform offers no other CDN, or when saving the recording to disk is the slow part. HLS and MPEG-DASH recordings are not compared.

Some servers close the connection when a recording falls behind. Mesio treats this as a failed connection, not as the end of the stream: the recording continues at once in a new file, from another CDN if the platform offers one.

## Raw Data Mode {#_3-raw-data-mode}

In Raw Data Mode, the **Mesio** engine writes stream data directly to disk as it arrives from the network, without parsing or processing media packets (headers, frames, metadata).

### Key Characteristics:
- **Reduced processing**: Skipping packet parsing and re-muxing reduces CPU and memory use.
- **Use cases**: High-bandwidth streams or resource-constrained environments (such as a low-end NAS or VPS). Use this mode only when the network is stable and the CDN or stream source does not change media headers or other stream structure.

### Limitations:
Because the headers and packet structures are not inspected, some advanced features are unavailable when Raw Data Mode is enabled:
- **Statistics**: Recording duration and bitrate stats cannot be calculated in real-time.
- **Segmentation**: The engine cannot detect frame boundaries or duration, so it cannot perform precise segmentation by size or duration.
- **Repair**: Features like FLV, HLS or DASH Consistency Fix cannot be applied as they require packet-level manipulation.

## HLS Consistency Fix (Mesio Exclusive) {#_4-hls-consistency-fix-mesio-exclusive}

Mesio's HLS download reactor and HLS fix pipeline have separate responsibilities:

- The **download engine** orders fetched segments, writes required fMP4 initialization data before dependent media, applies the configured gap policy, and preserves playlist discontinuities as output boundaries.
- The **consistency fix** starts a new output file when delivered segments contain incompatible codec, resolution, program-layout, or fMP4 initialization changes. It also enforces file-size and duration limits.

The pipeline does not rewrite timestamps inside TS or fMP4 payloads, recreate missing media, or transcode codecs. A skipped segment remains an observable gap; the pipeline keeps delivered output ordered and rotates when a detected format change requires a new file.

## MPEG-DASH Recording (Mesio Exclusive) {#mpeg-dash}

Mesio records MPEG-DASH (`.mpd`) streams, live or finished. When video and audio are delivered separately, as is usual for DASH, they are merged into one fragmented MP4 file. Common Encryption (CENC) DRM streams can be decrypted when keys are configured on the **DRM** tab (see [DRM Decryption](#drm)); WebM media and live manifests using `SegmentBase` are not supported, and subtitles are not recorded. See [how the DASH engine works](./mesio.md#mpeg-dash-engine).

**Fix DASH Streams** (`fix_dash`, default on) applies the same consistency fix as HLS to the merged output: it starts a new file on incompatible stream changes and enforces file-size and duration limits.

The other settings are on the **DASH** tab of a Mesio engine and are stored in its `dash` object. An empty field uses the default below.

| Setting | JSON field | Default | Meaning |
| --- | --- | --- | --- |
| Video Quality | `dash.video_quality` | `{"type": "highest"}` | Which video version is recorded: `highest` or `lowest` bandwidth, `{"type": "max_height", "height": 720}` for the best version at most that tall (the smallest picture when none fits), or `{"type": "closest_bandwidth", "bandwidth": 2500000}` in bits per second. |
| Audio Quality | `dash.audio_quality` | `{"type": "highest"}` | Which audio version is recorded in the chosen language: `highest`, `lowest`, or `closest_bandwidth`. |
| Preferred Audio Language | `dash.audio_language` | none | A language tag such as `en` or `pt-BR`. Any language is used when none matches. |
| Record Video | `dash.include_video` | `true` | Record the video track. |
| Record Separate Audio | `dash.include_audio` | `true` | Record separately delivered audio. Audio inside the video stream is kept either way. Video and audio cannot both be off. |
| Live Start Position | `dash.live_start` | `{"type": "auto"}` | Where a live recording starts: `auto` uses the delay the stream suggests, else three segments behind the live edge; `live_edge` starts at the newest segment; `{"type": "delay", "delay_ms": 6000}` starts that far behind the live edge. Finished streams always start at the beginning. |
| Download Concurrency | `dash.download_concurrency` | `5` | Segments downloaded at once, per track. |
| Segment Timeout (ms) | `dash.segment_timeout_ms` | `10000` | Time limit for one segment download. |
| Segment Retries | `dash.max_segment_retries` | `3` | Retries of a failed segment download. Refusals because of [rate limiting](./mesio.md#rate-limiting) are not counted. |
| Manifest Timeout (ms) | `dash.manifest_timeout_ms` | `15000` | Time limit for one manifest request, or for one read of a stream's index (see `SegmentBase` under [how the DASH engine works](./mesio.md#mpeg-dash-engine)). |
| Minimum Refresh Interval (ms) | `dash.min_refresh_interval_ms` | `1000` | Shortest time between live manifest refreshes; the manifest's own update period applies when longer. |
| Refresh Retries | `dash.max_refresh_retries` | `5` | Failed manifest refreshes in a row before the recording fails. Also how many times a failed read of a stream's index is retried. Refusals because of [rate limiting](./mesio.md#rate-limiting) are not counted. |

Counts and timeouts must be positive, except the retry counts and the live start delay, which may be `0`. A setting the engine cannot use fails the recording with a configuration error. In a template's [engine override](../reference/configuration-overrides.md#engines-override-template-only), each DASH setting can use the engine's setting (the field is left out), the default (`null`), or a custom value. An override storing `"dash": null` resets every DASH setting to its default. A template cannot be saved if, together with the engine's settings, it would record neither video nor audio.

To prefer DASH when a platform offers several formats, add `dash` to the streamer's or template's **Preferred Formats**. Some platforms, such as [TikTok](../platforms/tiktok.md), offer DASH only on request: their DASH streams are used only when `dash` is the first preferred format, whatever the quality and CDN preferences.

## DRM Decryption (Mesio Exclusive) {#drm}

Mesio natively decrypts ISO/IEC 23001-7 Common Encryption (`cenc`, `cbcs`, `cens`, and `cbc1`) streams for both MPEG-DASH and HLS fMP4 when you supply decryption keys. Decrypted output is standard clear fragmented MP4, so HLS/DASH consistency fixing, lossless cutting, and post-processing work as usual.

Settings live on the **DRM** tab of a Mesio engine and are stored in its `drm` object. Both DASH and HLS downloads use the same keys.

| Setting | JSON field | Default | Meaning |
| --- | --- | --- | --- |
| Decryption Keys | `drm.keys` | none | List of keys in `KID:KEY` format (32-character hex each; UUID hyphens and `0x` prefixes accepted), `*:KEY`, or bare 32-character hex `KEY`. Overrides matching KIDs loaded from `drm.key_file`. |
| Key File | `drm.key_file` | none | Path to a UTF-8 text file containing one `KID:KEY`, `*:KEY`, or `KEY` per line. Blank lines and `#` or `//` comments are ignored. |

In a template's [engine override](../reference/configuration-overrides.md#engines-override-template-only), **Decryption Keys** and **Key File** can inherit from the engine, reset to default (`null`), or override with custom values (an override storing `"drm": null` clears all DRM settings).

Limitations:

- You must supply the content decryption keys; Mesio does not include a Widevine, FairPlay, or PlayReady CDM to acquire licences from DRM licence servers.
- When no keys are configured, DRM-protected streams are refused as unsupported. When keys are configured but none match a track's KID, the recording fails with a decryption error.
- HLS MPEG-TS `SAMPLE-AES` encryption is not supported; only fMP4 CENC streams are decrypted.

## Lossless cutting {#lossless-cutting}

During a supported recording, open the **…** menu of the streamer card and select **Split file now**. The action appears only on recordings that support lossless cutting. While a cut is in progress, the card shows **Splitting…** and then **Finalizing…**. The recorder finishes the current file and continues in a new file within the same recording session. The cut does not re-encode media or reconnect to the source.

The action waits for a safe media boundary. Repeated clicks share the pending request. If no suitable boundary arrives within 30 seconds, the request expires and recording continues. The notification explains why: no new media arrived, no keyframe arrived (FLV), the stream's HLS segments are not marked as independently playable, or earlier files were still being finalized (FFmpeg and Streamlink). File finalization can take longer; success is shown after the old file is ready and the next file has started.

| Engine | Availability |
| --- | --- |
| Mesio FLV | Requires FLV consistency processing and the headers needed to start the next file. Video cuts wait for a keyframe. |
| Mesio HLS | Requires HLS consistency processing and an independently decodable TS or fMP4 segment. |
| Mesio DASH | Requires DASH consistency processing and an independently decodable segment. |
| FFmpeg | Requires experimental **Enable lossless cutting**, MP4, MKV, FLV, TS, or MOV output, and no custom output arguments. |
| Streamlink | Requires experimental **Enable lossless cutting**, the same output formats, and no extra Streamlink arguments. |

In the download engine configuration, turn on **Enable lossless cutting** for the FFmpeg or Streamlink engine you use. This setting is marked **Experimental** and is off by default, including for existing configurations. The JSON field is `enable_lossless_cutting` (default `false`). Changes apply to new recordings. Template engine overrides can turn it on or off, select **Default** for the default (off), or select **Use engine setting** to inherit the engine configuration. Mesio does not require this option.

When enabled for a supported FFmpeg or Streamlink mode, recording uses temporary chunks and assembles each final file after a manual cut, an automatic limit, or the end of recording. This experimental chunked mode also supports both duration and size limits together on FFmpeg and Streamlink. Final files become available only after assembly finishes, even when no manual cut is requested. This uses additional disk space and I/O during finalization. Final filenames follow your configured template, including `%i` when present. A numeric suffix such as `-001` is added only if that filename already exists. The recording attempt ID and unfinished remux files stay inside the `.srec-chunks-*` staging directory. When the option is off, or the output format or custom arguments are unsupported, the engine retains its existing recording behavior and the action does not appear. The engine settings warn when custom arguments prevent lossless cutting.

Stopping a recording ends acquisition within the engine's graceful stop timeout, then waits for the remaining files to be assembled, however long that takes. Only an application shutdown that runs out of time interrupts assembly. If FFmpeg or Streamlink exits unexpectedly, the chunks captured before the exit are still assembled; the unfinished last chunk stays in the staging directory.

If finalization fails, is interrupted by shutdown, or the backend stops unexpectedly, preserve the `.srec-chunks-*` directory in the recording output folder. Its `group-*.json` files identify the intended outputs, and `group-*.ffconcat` files describe the closed chunks. A retained manifest can be remuxed to a **new** output file using FFmpeg's concat demuxer with stream copy. Recovery is manual; an unfinished last chunk may require separate inspection. Do not delete the staging files until the recovered output has been checked.

## Streamlink FFmpeg Executable {#streamlink-ffmpeg-executable}

The Streamlink download engine accepts an optional `ffmpeg_path` in its backend
engine configuration JSON. `binary_path` selects Streamlink itself; `ffmpeg_path`
selects the separate FFmpeg process that remuxes its output:

```json
{
  "binary_path": "streamlink",
  "ffmpeg_path": "/opt/media-tools/ffmpeg",
  "quality": "best"
}
```

The backend selects the configured `ffmpeg_path` first, then the `FFMPEG_PATH`
environment variable, then `ffmpeg` from `PATH`. Omit the field or set it to `null`
to retain the environment/default behavior. Paths containing spaces are passed
as one executable path, without shell quoting or arguments. The choice is made
when the engine instance is constructed; an environment change requires a backend
restart. An explicit path does not inherit settings from any registered FFmpeg
engine, and a missing executable fails recording startup instead of falling back.
Empty or whitespace-only strings are explicit executable values, not a request
for fallback; use omission or `null` to clear the override.

The engine editor exposes **FFmpeg Path** and preserves it when other settings
change. Clearing the field removes it, restoring the environment/default lookup.
Enter the path on the backend server without shell quotes; path text is
preserved exactly.

In a template's Streamlink override, **Use engine setting** leaves the field out
and inherits the engine path. **Default (FFMPEG_PATH or ffmpeg)** instead writes
an explicit `null`, clearing the engine path for that template so `FFMPEG_PATH`
or `ffmpeg` is used. **Custom** sets a path for the template.

## Executable Checks {#executable-checks}

FFmpeg and Streamlink version checks have a three-second deadline, followed by bounded process cleanup if needed. Engine tests and custom-engine resolution run these checks asynchronously. An executable that cannot be started or does not finish its version check before the deadline is reported unavailable. Synchronous startup initialization waits for the same bounded check.

Missing named engine configurations retain the default-engine fallback. Database access failures, malformed saved settings, and invalid overrides fail resolution instead of silently changing the effective configuration.

## Stopping Streamlink Recordings {#stopping-streamlink-recordings}

Stopping a Streamlink recording asks Streamlink to exit, waits up to three seconds for it, and then terminates it. FFmpeg then finalizes everything it has received, within the recording's stop deadline. Data still buffered inside Streamlink is lost, so the final file can miss its last few seconds. On Windows, Streamlink receives no exit request and is terminated after that wait; it keeps recording during the wait, so the file can run up to about three seconds past the stop. See [stopping mechanics](../development/engines.md#stopping-streamlink-recordings).

For download-session and media-repair architecture, see [Mesio internals](./mesio.md).

<LegacySection id="recording-filenames-and-telemetry">

This section is now in [Recording engine internals](../development/engines.md#recording-filenames-and-telemetry).

</LegacySection>

<LegacySection id="_5-mesio-architecture">

This section is now in [Mesio Engine](./mesio.md).

</LegacySection>
