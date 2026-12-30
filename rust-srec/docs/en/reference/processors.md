# Action reference

Choose actions when editing a workflow or action preset. Workflow JSON and the API call actions processors and identify them by the processor ID below. For complete examples, see [Set up post-processing](../concepts/pipeline.md).

## Built-in actions {#built-in-processors}

Each post-processing step runs one action:

| Processor ID | Action | Function | Core Parameters |
|--------------|--------|----------|-----------------|
| `remux` | **Convert** | Changes container format, optionally re-encoding | `format`, `video_codec`, `audio_codec`, `crf`, `preset`, `hwaccel`, `hwaccel_device`, `start_time`, `duration`, `end_time`, `include_recording_metadata`, `remove_input_on_success` |
| `merge` | **Merge** | Concatenates same-codec recording parts into one video without re-encoding (FFmpeg `concat` demuxer) | `format`, `output_path`, `faststart`, `overwrite`, `remove_input_on_success`, `passthrough_non_video`, `extra_args` |
| `danmaku_factory` | **Chat to subtitles** | Converts danmaku XML to ASS subtitles built-in (invoking an external DanmakuFactory binary via `binary_path` or `DANMAKU_FACTORY_PATH` is **deprecated** and will be removed in a future release) | `resolution_mode`, `width`, `height`, `font_name`, `font_size`, `bold`, `opacity`, `outline`, `shadow`, `display_area`, `scroll_time`, `scroll_speed`, `density`, `block_modes`, `show_msgbox`, `stat_modes`, `binary_path` (deprecated), `args`, `extra_args`, `delete_source_xml_on_success` |
| `ass_burnin` | **Burn chat in** | Hard-burns ASS subtitles into the matching video (the official Docker image pre-installs `fontconfig` and `fonts-wqy-microhei` for automatic CJK fallback) | `match_strategy`, `video_codec`, `video_bitrate`, `crf`, `preset`, `hwaccel`, `hwaccel_device`, `fonts_dir`, `output_options`, `delete_source_videos_on_success` |
| `thumbnail` | **Thumbnail** | Extracts a video frame as an image. `filename_suffix` is added after the video's name; give each step its own when several make thumbnails of one video | `timestamp_secs`, `width`, `quality`, `preserve_resolution`, `filename_suffix` |
| `audio_extract` | **Extract audio** | Extracts an audio track | `format`, `bitrate`, `sample_rate`, `channels`, `output_path` |
| `compression` | **Archive** | Bundles files into a ZIP or tar.gz archive | `format`, `compression_level`, `output_path`, `overwrite`, `preserve_paths` |
| `rclone` | **Upload** | Cloud synchronization | `destination_root`, `config_path`, `operation`, `time_anchor`, `max_retries`, `bwlimit`, `bwlimit_file`, `transfers`, `checkers`, `tpslimit`, `tpslimit_burst`, `multi_thread_streams`, `multi_thread_cutoff`, `args`, `proxy_route` |
| `rship` | **Upload** | Crash-resumable multi-cloud transfer via [rship](https://hua0512.github.io/rship/) | `destination_root`, `binary_path`, `config_path`, `state_dir`, `operation`, `time_anchor`, `max_retries`, `bwlimit`, `transfers`, `adaptive`, `part_concurrency`, `chunk_size`, `max_buffer_mem`, `tpslimit`, `drive_stop_on_upload_limit`, `checksum`, `strict_source`, `args`, `proxy_route` |
| `baidupcs` | **Upload** | Baidu Netdisk upload via BaiduPCS-Go | `destination_root`, `binary_path`, `config_dir`, `policy`, `norapid`, `max_retries`, `remove_source_after_upload`, `time_anchor`, `args`, `proxy_route` |
| `aliyunpan` | **Upload** | Aliyun Drive upload via [aliyunpan](https://github.com/tickstep/aliyunpan) | `drive`, `drive_id`, `destination_root`, `binary_path`, `config_dir`, `policy`, `norapid`, `parallel`, `block_size_kb`, `timeout_secs`, `max_retries`, `remove_source_after_upload`, `time_anchor`, `args`, `proxy_route` |
| `clouddrive2` | **Upload** | Upload to any drive mounted in CloudDrive2, through CloudDrive2's own API | `destination_root`, `time_anchor`, `max_retries`, `remove_source_after_upload` |
| `copy_move` | **Copy or move** | Copies or moves local files | `operation`, `destination`, `time_anchor`, `overwrite`, `exclude_patterns` |
| `strm` | **Create STRM** | Writes a `.strm` link file for each video or audio file, so a media server can play it from cloud storage | `destination`, `content`, `time_anchor`, `copy_companions` |
| `metadata` | **Embed metadata** | Embeds metadata tags into the media file with FFmpeg. Every tag accepts `{streamer}`, `{title}`, `{platform}` and time placeholders (such as `%Y-%m-%d`), which use the start time of the stream | `title`, `artist`, `date`, `album`, `comment`, `custom`, `remove_input_on_success` |
| `delete` | **Delete** | Deletes the files it receives, that is, the outputs of the steps it depends on. Under **Stream ended** it keeps files made under **Part + chat ready** unless `include_paired_outputs` is on | `max_retries`, `retry_delay_ms`, `include_paired_outputs` |
| `execute` | **Run command** | Runs a program or custom shell command | `program`, `args` or `command`, `input_kinds`, `scan_output_dir`, `scan_extension` |

FFmpeg-based actions use `FFMPEG_PATH` when it is set, and the external-tool actions read their own [path variables](./environment.md#external-tools).

### Hardware-accelerated encoding {#hardware-encoding}

Both **Convert** (`remux`) and **Burn chat in** (`ass_burnin`) support CPU software encoding (including `libx264`, `libx265`, `libvpx-vp9`, `libaom-av1` and `libsvtav1`) as well as hardware-accelerated video encoding across all major GPU platforms:

| Accelerator (`hwaccel`) | Hardware encoders (`video_codec`) | Quality parameter | Notes |
|-------------------------|-----------------------------------|-------------------|-------|
| `cuda` (NVIDIA) | `h264nvenc`, `hevcnvenc`, `av1nvenc` (`*_nvenc` aliases accepted) | `-rc vbr -cq` (`-b:v 0` when no bitrate is set; 0–51, AV1 0–63, lower is better) | Uses `p1`–`p7` presets (legacy `ll`/`hq`/etc. saved presets auto-map to `p1`–`p7` + `-tune` for FFmpeg 8.x) and `scale_cuda` when scaling without CPU filters. |
| `qsv` (Intel) | `h264_qsv`, `hevc_qsv`, `av1_qsv`, `vp9_qsv` | `-global_quality` (1–51, lower is better) | Supports `veryfast`–`veryslow` presets and `scale_qsv`. Optional Linux render node via `hwaccel_device`. |
| `vaapi` (Linux Intel / AMD) | `h264_vaapi`, `hevc_vaapi`, `av1_vaapi`, `vp9_vaapi` | `-qp` (H.264/HEVC) or `-rc_mode CQP -global_quality` (AV1/VP9); switches to QVBR when `video_bitrate` is also set | Automatically initialises `/dev/dri/renderD128` (override with `hwaccel_device`), uploads CPU-filtered frames (`fps`, `subtitles`) with `format=nv12\|vaapi,hwupload`, and scales with `scale_vaapi`. |
| `videotoolbox` (macOS) | `h264_videotoolbox`, `hevc_videotoolbox` | `-q:v` (1–100, **higher is better**) | Apple Silicon supports `-q:v`; on Intel Macs set `video_bitrate` instead (which suppresses `-q:v`). |
| `d3d11va` / `amf` (AMD) | `h264_amf`, `hevc_amf`, `av1_amf` | `-rc cqp -qp_i/-qp_p` (switches to `-rc qvbr -qvbr_quality_level` when `video_bitrate` is also set) | Uses `-quality` (`speed`, `balanced`, `quality`; plus `high_quality` on `av1_amf`). |
| `vulkan` (Cross-platform) | `h264_vulkan`, `hevc_vulkan`, `av1_vulkan` | `-rc_mode cqp -qp` | Initialises Vulkan device (`hwaccel_device`, e.g. `0`), uploads frames via `format=nv12\|vulkan,hwupload`, and scales with `scale_vulkan`. |

Any other encoder supported by your FFmpeg build (such as `h264_v4l2m2m` or `libopenh264`) can be entered under **Custom FFmpeg encoder…**. When editing a **Convert** or **Burn chat in** step, the web interface automatically probes the host FFmpeg binary and marks working accelerators and encoders as **Available** (with a refresh button beside **Hardware Acceleration** to re-detect after driver or device changes). In **Burn chat in**, subtitles always render on the CPU before hardware upload so hardware encoding works cleanly with ASS subtitle rendering. For Docker GPU passthrough setup, see [NVIDIA GPU](../getting-started/docker.md#nvidia-gpu) and [Intel and AMD GPUs](../getting-started/docker.md#intel-and-amd-gpus).

`rclone`, `rship`, `baidupcs`, `aliyunpan`, and `clouddrive2` retry a failed upload within the same job run when the workflow step does not configure its own retry budget; each retry is noted in the job log, and the job's progress and the top bar show which attempt is running. When the workflow step sets `retry.max_attempts` above `1`, each job run performs a single attempt and defers retries to the workflow step's backoff schedule so upload slots are not held during long waits. Rate-limit or quota errors in `rclone` and `rship` also stop further in-run retries immediately, and permanent errors (such as missing config sections, revoked or expired credentials, sync conflicts, or missing paths) fail without retrying.

### Check before the source is removed {#source-check}

**Convert**, **Merge**, **Burn chat in** and **Embed metadata** can delete their source files once the new file is ready (`remove_input_on_success`, or `delete_source_videos_on_success` and `delete_source_ass_on_success` for `ass_burnin`). FFmpeg can report success although it skipped a damaged part of a recording, so these steps compare the new file with its source first. Without one of these options nothing is checked.

| Result of the check | What happens |
| --- | --- |
| The new file holds the same content | The source is deleted. |
| Content is missing, the source cannot be read to its end, or an FLV or MPEG-TS source is damaged | The step fails and the source stays. The new file is discarded, so no later step uses it. |
| The check cannot be sure, for example because `ffprobe` is missing or reports errors in an MKV source | The source stays and the job log says why. The new file is kept and later steps continue. |

- **Copied tracks** must keep every packet from the first keyframe on.
- **Re-encoded or cut tracks** are compared by playing time without pauses of more than 1.5 seconds. They may be shorter by 1 second plus 0.1%. A changed frame rate is accepted, and with `start_time`, `duration` or `end_time` only the chosen part counts.
- **Tracks you leave out** with `map_streams`, `-an`, `-vn` or `audio_codec` set to `none` are not missing. Other tracks are: without `map_streams`, FFmpeg takes only one video and one audio track. FFmpeg also leaves out a track that starts late in a recording. With `map_streams` or `-map`, the check cannot tell whether you wanted that track, so the source stays. The parts of a merge also stay when one of them has such a track.
- **Your own FFmpeg options and filters** can shorten a file on purpose. If the file is then shorter than expected, the source stays and the step continues.
- **Usual flaws of recordings** are accepted, such as an end that is cut off or stream segments lost by the network.

The check reads the source and the new file once in full, so it takes about as long as copying a file of that size. It needs `ffprobe` (see `FFPROBE_PATH` in the [environment reference](environment.md)).

### Merge (`merge`) {#merge-merge}

The `merge` processor (aliases: `concat`, `join`) concatenates multiple video parts from a recording session into a single file using FFmpeg's `concat` demuxer (`-c copy`, no re-encoding). It belongs under the **Stream ended** stage so it receives all recorded parts together.

| Key | Description | Default |
|-----|-------------|---------|
| `format` | Output container extension (such as `mp4`, `mkv`, `flv`, `ts`). When omitted, uses the first video part's container. | first input's extension |
| `output_path` | Optional output file template supporting `{streamer}`, `{title}`, `{platform}` and time placeholders (such as `%Y%m%d`). When omitted, writes `<first_stem>_merged.<ext>` next to the first video part. Must not match any input video path. | derived |
| `faststart` | Pass `-movflags +faststart` when writing MP4, MOV or M4V outputs so playback starts immediately. | `true` |
| `overwrite` | Replace an existing output file at the destination. With `false`, the step fails if the target already exists. | `true` |
| `remove_input_on_success` | Delete the merged source video parts after the merged video [passes the check](#source-check). | `false` |
| `merge_chat` | Also join the `.xml` chat files of the parts into one next to the merged video. See [Merged chat](#merged-chat). | `true` |
| `delete_source_xml_on_success` | Delete the parts' chat files once the merged one has all of their content. | `false` |
| `passthrough_non_video` | Pass companion non-video files (the merged `.xml` chat, `.ass` subtitles, or `.jpg` thumbnails) through to downstream steps alongside the merged video. | `true` |
| `extra_args` | Additional FFmpeg arguments appended before the output path. | `[]` |

Videos are ordered by their recording segment order from the session manifest (a version that an earlier step made, such as a converted or tagged copy, is recognised by its file name), with any additional videos following in input order. When the **Part + chat ready** stage made a video from a part, such as a burned-in copy, `merge` joins that video and leaves the part's other videos out: they are neither passed on nor deleted. If the stage made several videos from one part, the first one is used.

Because `-c copy` does not re-encode, `merge` first checks with `ffprobe` that every part fits the first one. It does not merge when:

- a part has audio or video that the first part lacks;
- the video or audio codec, the audio sample rate or the AAC profile changes;
- the HEVC settings change (for example with the resolution) and the part does not repeat them inside the video;
- only some of the parts are MPEG-TS files;
- the tracks of the parts are in a different order or timed differently, and none of the parts is an MP4 file with all the tracks.

If one of the parts is such an MP4 file, `merge` first copies the parts whose track order or timing differs into temporary MP4 files that match it, for example when only some parts have chat burned in or the frame rate changes. This does not re-encode anything, but needs free space for the copies next to the output until the merge ends.

When the videos made by **Part + chat ready** cannot be joined, for example because a part without chat has no burned-in copy and was recorded in another codec, `merge` tries the parts' own recordings instead. If those fit, it joins them and passes the videos it could not use on to downstream steps.

If nothing fits, the job completes as **Done — nothing to do** (`tracks_differ`), its log names the part and the reason, every part is kept even when `remove_input_on_success` is enabled, and the inputs pass through to downstream steps. Re-encode the parts to the same format first if you need a single file. A part without audio after a first part with audio can still be merged. If the parts cannot be checked, for example because `ffprobe` is missing, they are merged and the source files are kept.

When a session has only one video part, `merge` does not launch FFmpeg: the job completes as **Done — nothing to do** (`single_input`), keeps the original file untouched (never deleting it even when `remove_input_on_success` is enabled), and passes the inputs through to downstream steps.

#### Merged chat {#merged-chat}

The merged chat file has the name of the merged video, such as `part_merged.xml` next to `part_merged.mp4`, so players load the two together. If that is already the name of a part's chat file, `_merged` is added. The messages, gifts, super chats and guard purchases of every part move to their place in the merged video and otherwise stay as they were recorded. Messages sent after a part's video had ended appear where the next part starts.

Downstream steps receive the merged chat file in place of the parts' files, which stay on disk unless `delete_source_xml_on_success` is enabled. After that, the parts' chat can no longer be opened from the recording's page. A part without chat still counts towards the times of the parts after it. Subtitles (`.ass`) are not joined: run **Chat to subtitles** after `merge` to get subtitles for the merged video.

A problem with the chat never stops the video from being merged. The parts keep their chat files, and the log gives the reason, when the length of a part is unknown (for example without `ffprobe`), when no chat file can be read, or when the merged file already exists and `overwrite` is disabled. If only some of the content cannot be read, the rest is merged and the parts' files are kept.

### Chat to subtitles (`danmaku_factory`) {#danmaku-factory}

The `danmaku_factory` processor (aliases: `danmu_to_ass`, `danmu`) converts danmaku XML files to `.ass` subtitles in-process using the built-in Rust engine. Because a single streamer may broadcast in different orientations across parts (for example, landscape games and portrait outdoor streams), you can control how the ASS canvas resolution (`PlayResX` × `PlayResY`) is chosen per part with **Canvas Resolution** (`resolution_mode`):

| Value | Behaviour |
|-------|-----------|
| `match_aspect` | Probes the paired part's video (accounting for pixel aspect ratio and rotation metadata) and matches its aspect ratio while aligning the shorter edge to the configured baseline (`1080` by default). For example, `1280×720` and `1920×1080` both map to `1920×1080`, while `720×1280` and `1080×1920` map to `1080×1920`, keeping font size and outline proportions uniform across 720p, 1080p and 4K. |
| `match_video` | Probes the paired part's video and applies its display pixel dimensions directly (accounting for pixel aspect ratio and rotation metadata). |
| `fixed` | Always uses `width` × `height` (`1920×1080` by default) without probing video. |

When `resolution_mode` is omitted, `danmaku_factory` defaults to `match_aspect` whenever both `width` and `height` are unset (and neither `args` nor `extra_args` specifies a resolution flag), or `fixed` when explicit dimensions or resolution flags are configured. If `extra_args` sets both canvas dimensions explicitly (such as `-r 1600x900`), probing is skipped.

FLV, MP4/M4V/MOV/fMP4 and MPEG-TS/M2TS recordings are probed in-process by the built-in Rust parsers without requiring FFmpeg or FFprobe. Other containers (such as MKV, WebM or AVI) fall back to FFprobe (using `FFPROBE_PATH`).

Under **Part + chat ready** and **Stream ended**, each `.xml` file is matched to its part's video through the session pairing first (including remuxed or derivative copies such as `_remux` and `_meta` by stem), then by file stem among job inputs; under **Every part**, it checks for a same-stem sibling video on disk. When no video is found, or if probing fails (logged as a warning), conversion falls back to `width` × `height` (`1920×1080` by default). Whenever the effective canvas differs from `1920×1080`, the default paid message box geometry also adapts to fit portrait and smaller canvases unless overridden via `args` or `extra_args`.

### Upload proxy {#upload-proxy}

Each `rclone`, `rship`, `baidupcs` and `aliyunpan` step chooses how it connects under **Proxy** (`proxy_route`): **Inherit** (the default) follows the global **Default proxy**, or the step uses **Direct**, **System proxy** or a [saved proxy](../concepts/configuration.md#saved-proxies). Uploads go to cloud storage rather than a platform, so platform, template and streamer proxy settings do not apply to them. The tools read the proxy from their environment: **Direct** starts them without any proxy variable, **System proxy** passes on the server's, and a saved proxy is passed as `HTTP_PROXY` and `HTTPS_PROXY` (plus `RSHIP_PROXY` for `rship`), login included. `http`, `https`, `socks5` and `socks5h` proxies all work. The route is resolved when the job starts; a job whose saved proxy has been deleted fails instead of connecting directly. A saved proxy cannot be deleted while an action preset or a post-processing step chooses it, and its password is hidden in job logs and tool output. Logins, drive switches and quota checks on BaiduPCS-Go and Aliyunpan account cards follow the Default proxy, and an automatic BaiduPCS-Go re-login during an upload uses the step's proxy; commands that only update local state, such as logging out, use no proxy.

With any choice other than **System proxy**, the tools' own proxy settings must not override it. rclone ignores `RCLONE_HTTP_PROXY` and `rship` ignores `RSHIP_PROXY` from the host environment; a step whose **Extra Arguments** include `--http-proxy` (for rclone) or `--proxy` (for rship) fails. For rclone and `rship` the step's proxy applies to remotes that connect over HTTP, such as most cloud storage; SFTP, FTP and other remotes that do not use HTTP, and remotes on the local machine, are not routed through it (for rclone they use the proxy options of their remote in the rclone config file instead). BaiduPCS-Go (`config set -proxy`) and `aliyunpan` (`aliyunpan_config.json`'s `"proxy"` field) both prefer the proxy set in their own config, so the step, login or quota check fails until that setting is cleared; the account card still shows the signed-in account and the reason the quota could not be read.

A `clouddrive2` step has no **Proxy** setting: it always connects to CloudDrive2 directly and ignores **Default proxy** and the proxy environment variables. How CloudDrive2 itself reaches its drives is set in CloudDrive2.

### Execute (`execute`) {#execute-execute}

In the preset editor or a workflow step's configuration dialog, choose **Shell command** or **Program and arguments** under **Execution mode**. Existing shell commands open in shell mode without conversion. Switching modes clears the previous command or program and arguments; the output scan settings are shared and retained.

In program mode, enter the executable in **Program** and use **Add argument** for each argument in order. Each box holds one complete argument, including spaces, quotes, line breaks, or an empty string. Remove a box to omit that argument; leaving it blank passes an empty argument. Saving includes only the selected mode's fields.

Use `program` and `args` to run an executable directly, without a shell:

```json
{
  "program": "ffmpeg",
  "args": ["-nostdin", "-n", "-i", "{input}", "-c", "copy", "/recordings/converted/{streamer}_%Y%m%d_%H%M%S.mp4"],
  "scan_output_dir": "/recordings/converted",
  "scan_extension": "mp4"
}
```

Workflow steps receive no output paths, so `{output}`, `{outputN}` and `{outputs_json}` are empty there. Name the file in the arguments and set `scan_output_dir` (which accepts the same placeholders) so the file is handed to the next step: files that were not in the directory before the command started and were modified after it started are the step's outputs. Without a scan directory the inputs pass through unchanged. The step's size metrics and its list of succeeded inputs cover every input the command received and every output it detected, and a scan directory that cannot be read fails the step instead of reporting no outputs.

Under **Every part** the command runs once per recorded file, and with **Record chat** on that includes each chat file. For a command that only suits some files, choose them under **Files to run on** (`input_kinds`, a list of `video`, `audio`, `chat`, `subtitle`, `image`, `archive` and `other`). The placeholders then hold only files of those kinds, the others go straight to the next step, and the command does not run when none of them arrive. Without this setting the command receives every file, and also runs when there are none, for example after a **Delete** step.

`program` is a fixed executable name on `PATH` or an executable path; it does not expand placeholders. Each `args` entry is one argument, including an empty string. Arguments support the same file, metadata, JSON-array, and time placeholders as `command`. Under **Part + chat ready** and **Stream ended**, `{manifest_json}` expands to the JSON session pairing (which danmu file belongs to which video, per segment, and under **Stream ended** a `paired` list of the files **Part + chat ready** made from it); elsewhere it expands to `null`. Inserted values stay literal: quotes, spaces, shell operators, environment-variable references, and further placeholder text are not interpreted. Do not add shell quotes around an argument. The called program still interprets its own options.

Omitting `args` passes no arguments. Use either `program` with optional `args`, or `command`; combining them fails the step. On Windows, `program` rejects `.bat` and `.cmd` files because Windows would run them through a shell. Use `command` for batch scripts. Both modes retain output-directory scanning, pipeline output handling, timeouts, and process cleanup.

Shell syntax follows the server's operating system, regardless of the browser's operating system. For example, `ffmpeg -nostdin -n -i {input} -c copy {input}.mp4` uses a fixed native executable with placeholder arguments and works with the supported template grammar on both platforms, when FFmpeg is installed on the server.

Command templates without recognized placeholders retain their existing shell behavior. With placeholders, the compiler accepts a bounded grammar and passes substituted data through process-local bindings. Placeholders may appear in ordinary argument words or file redirect targets; the command name must be fixed. Unknown and out-of-range placeholders remain literal. A bare empty value contributes no word, while existing quotes retain an empty argument. Empty redirect targets fail before launch.

| Value-bearing templates | Accepted structure |
| --- | --- |
| POSIX | Bare, single-quoted and double-quoted argument fragments; `;`, LF newlines, `&&`, `\|\|`, pipes, `<`, `>`, `>>`, and literal descriptor duplication such as `2>&1` |
| Windows | Fixed native executable names/paths; quoted or bare argument fragments; `&`, `&&`, `\|\|`, file redirects and literal descriptor duplication. Literal-only `echo` and `ver` stages may accompany native commands. |

Templates with placeholders reject command substitution, arithmetic, parameter expansion, here-documents, command groups, assignment prefixes, command-name expansion (including POSIX brace forms) and nested shell wrappers before launch.

Windows additionally rejects pipes, multiline templates, batch scripts, builtin stages with placeholders, literal `%`/`!`/`^` characters in the template, control characters in substituted words, and ambiguous literal quote/backslash combinations. These template-character restrictions apply inside quotes too; put that data in `args` or a placeholder value.

Windows assembles each complete argument before applying the backslash-quote encoding used by common C-style and Shell32 parsers. Programs with custom argument parsers must accept that encoding; follow the called program's argument or data-interface requirements. Redirect filenames use separate rules and cannot contain a double quote.

Windows commands with placeholders require a normal native executable path (wildcards and `\\?\` extended paths are rejected) and must fit within Windows `cmd.exe`'s 8,191-character command-line limit. For large JSON arrays such as `{inputs_json}` or `{manifest_json}`, use `program` and `args` (or pass data via a file) instead.

Use `program` and `args`, or a fixed script with a documented argument/data interface, for unsupported forms. Do not place untrusted values into that program's code or expression arguments: the called program still interprets its own options.

### Archives (`compression`) {#archives-compression}

The `compression` processor bundles its input files into a single archive. It does not re-encode media; the files go in as they are.

| Key | Description | Default |
|-----|-------------|---------|
| `format` | `zip` or `targz` (gzipped tar) | `zip` |
| `compression_level` | `0`–`9`. `0` skips compression — stored entries for `zip`, an uncompressed gzip stream for `targz` — which is the sensible choice for already-compressed video. A value above `9` fails the step rather than being clamped. | `6` |
| `output_path` | Archive to write. When omitted, it is derived from the first input: same directory, same name, with the input's extension replaced by the format's, so `/rec/video.flv` produces `/rec/video.zip`. A single input that is not a video keeps its extension, so `/rec/video.xml` produces `/rec/video.xml.zip`. | derived |
| `overwrite` | Replace an existing archive at that path. With `false`, the step fails instead. | `true` |
| `preserve_paths` | Store each input under its full path inside the archive, minus the leading separator: `/srv/recordings/x/a.mp4` becomes the entry `srv/recordings/x/a.mp4`. The paths are not made relative to a common base. With `false`, every entry is a bare filename at the archive root. | `false` |

The processor accepts a batch, so a step that receives several files from its dependencies produces one archive containing all of them. Its output is the archive path only — the inputs are not deleted, and a `delete` step depending on it removes the archive, not the sources.

Two inputs that would be stored under the same entry name, typically the same file name from two folders with `preserve_paths` off, are rejected before any archive is written. Enable `preserve_paths` or rename one of them.

ZIP entries are always written with ZIP64 sizes, so a single recording larger than 4 GiB archives correctly. The cost is 40 bytes per entry, and the archives still open with ordinary ZIP tools.

### Rship (`rship`) {#rship-rship}

The `rship` processor transfers recordings to cloud or remote storage using [rship](https://hua0512.github.io/rship/) (bundled in the Docker image; install it separately for bare-metal setups and set `RSHIP_PATH` if it is not on `PATH`). It covers S3-compatible stores (AWS S3, Cloudflare R2, Backblaze B2, MinIO, Wasabi, and others), Google Drive, Google Cloud Storage, OneDrive and SharePoint, Azure Blob Storage, Dropbox, WebDAV (Nextcloud, OwnCloud, Alist, Synology NAS, InfiniCloud), SFTP, `crypt` overlays, and local directories with bounded memory (`--max-buffer-mem`) and SQLite WAL crash-resumable checkpoints.

- **Remotes and state**: configure remotes in `rship`'s `config.toml` (for example with `rship auth`, `rship config add`, or `rship config import-rclone` inside the container or on the host). In Docker, `RSHIP_CONFIG=/app/config/rship/config.toml` and `RSHIP_STATE_DIR=/app/config/rship/state` store both configuration, OAuth tokens, and multipart/resumable upload checkpoints in the mounted `/app/config` volume; per-preset `config_path` and `state_dir` override them when needed. `rship`'s `[defaults]` and `[profiles.<name>]` presets in that file also apply to uploads, and a profile can be selected in **Extra Arguments** with `--profile <name>`.
- **Operations**: `copy` (default) and `sync` pass their local input paths through to downstream steps; `move` deletes each source file only after its remote upload is committed and produces no local outputs. `sync` requires batch inputs (two or more files) and updates those files on the remote to match their local copies; remote files outside the batch are left untouched.
- **Retries and limits**: each attempt runs a single transfer pass (`--retries 1` unless overridden in `args`) while `rship`'s state database resumes committed parts across attempts. Rate-limit and daily upload quota errors (including Google Drive's 750 GiB daily cap when **Stop on Google Drive daily upload limit** is enabled) stop remaining in-run retries immediately so the upload worker is freed, while keeping the workflow step eligible for scheduled retries. `rship` uploads share the **Max Uploads** pool with `rclone` and `baidupcs` and can run concurrently up to that limit. Avoid setting `max_concurrent_processes` in `rship`'s `config.toml` below **Max Uploads** (or omit it and let **Max Uploads** control concurrency): concurrent uploads waiting on an `rship` process slot can cause pre-upload directory creation (`rship mkdir`) to hit its 60-second timeout.

### Baidu Netdisk (`baidupcs`) {#baidu-netdisk-baidupcs}

The `baidupcs` processor uploads recordings to Baidu Netdisk through the external [BaiduPCS-Go](https://github.com/qjfoidnh/BaiduPCS-Go) CLI (bundled in the Docker image; install it separately for bare-metal setups and point `BAIDUPCS_PATH` at it if it is not on `PATH`).

- **Login**: open any `baidupcs` preset in the web UI and use the account card to log in with a pasted cookie string (recommended) or BDUSS + STOKEN. Credentials are handed to BaiduPCS-Go and the session persists in its config directory (`BAIDUPCS_GO_CONFIG_DIR`); the same card shows the active account and quota. Enable **Remember for automatic re-login** to also store the credentials server-side (plaintext, like platform cookies): upload jobs then log in again by themselves when the session turns out to be expired — checked before the first attempt and once more before a retry. When a replayed login is rejected (typically because the stored session token was invalidated by a password change), a high-priority `baidupcs_relogin_failed` notification fires and further attempts pause for an hour, so dead credentials produce one alert instead of a failed Baidu call per job. Logging out forgets the stored credentials.
- **Destination**: `destination_root` supports the usual `{streamer}`/`{title}`/time placeholders and always resolves to an absolute Netdisk path. Missing folders are created during upload.
- **Retries**: BaiduPCS-Go's exit code does not reflect upload results, so rust-srec parses its per-file output markers. Retries (in-run, workflow, and manual job retries) carry forward files already confirmed uploaded to the same account and destination so only unconfirmed files are re-sent; with the default `skip` policy plus rapid-upload detection, retries avoid re-uploading already confirmed files. When some files of a batch fail, the step fails and each file's own result (uploaded, skipped or failed) is recorded. Two inputs with the same file name are rejected before uploading, because every file is uploaded directly to the destination folder. Files that Baidu rejects outright (an illegal name, a file over the size limit, an unreadable file or an exhausted quota) are recorded as failed and are not re-sent by later attempts within the same run. When every remaining failed file was rejected permanently, the workflow step fails immediately without spending further retry attempts (if a batch mixes permanent rejections with transient failures, later workflow retries still run the remaining failed files). A large batch is uploaded through several BaiduPCS-Go invocations so the command line stays within the platform limit, and the login check that precedes an upload is not written to the job log.
- **Limits**: single files above 128 GB are rejected by Baidu, and interrupted transfers restart from the beginning (BaiduPCS-Go v4 no longer supports resume). Upload jobs run one BaiduPCS-Go process at a time because the tool's local state store is single-writer; avoid running the CLI manually against the same config directory while jobs are active. Further upload jobs stay queued until the running one finishes, shown as queued uploads in the top bar; their timeout (the step's [`timeout_secs`](./workflows.md#per-step-retries-and-timeouts), otherwise the **IO Job** timeout) starts only when they start running. Baidu Netdisk uploads count toward **Max Uploads** together with rclone and rship uploads, and not toward **Max IO Jobs**. Before sending a file, BaiduPCS-Go reads the whole file to check whether Baidu already has a copy, unless **Disable rapid upload** is on; for a large recording this can take minutes, and the job shows **Preparing…** meanwhile.

- **Login caveats**: credentials are passed over stdin rather than command-line flags and are never written to BaiduPCS-Go's command history; only the active account entry in `pcs_config.json` is updated on success. Do not run external `BaiduPCS-Go` commands against the same config directory concurrently — if the config file changes externally during login, the update is rejected. Custom binaries must be compatible with BaiduPCS-Go v4's interactive stdin command interface and `pcs_config.json` layout. Login attempts time out after 60 seconds, and pasted credentials cannot contain line breaks or NUL characters.

### Aliyun Drive (`aliyunpan`) {#aliyun-drive-aliyunpan}

The `aliyunpan` processor uploads recordings to Aliyun Drive through the external [tickstep/aliyunpan](https://github.com/tickstep/aliyunpan) CLI (bundled in the Docker image; install it separately for bare-metal setups and set `ALIYUNPAN_PATH` if it is not on `PATH`).

- **OAuth sign-in**: open any `aliyunpan` preset in the web UI and click **Log in** on the **Aliyun Drive Account** card. rust-srec launches `aliyunpan login` in an isolated staging directory, displays the 5-minute Aliyun Drive OAuth authorization link (with open and copy actions), and commits the refreshed account into `aliyunpan_config.json` once you confirm authorization. `aliyunpan` refreshes its own OAuth tokens automatically; when a refresh token eventually expires or is revoked, upload steps fail immediately as non-retryable so you can sign in again from the account card.
- **Target drive & destination**: choose **Account default drive** (`default`), **Backup drive** (`backup`), or **Resource library** (`resource`), or set an explicit **Drive ID Override** (`drive_id`) in **Advanced** (and switch the account's default drive directly from the account card). `destination_root` supports `{streamer}`, `{title}`, `{platform}` and time placeholders and always resolves to an absolute Aliyun Drive path; missing folders are created automatically.
- **Retries & progress**: like BaiduPCS-Go, `aliyunpan`'s exit code does not report per-file status, so rust-srec parses its marker lines and progress bars. Confirmed uploads are bound to the signed-in account, target drive, normalized remote path and local file version and carried forward across in-run, workflow and manual retries. With **Same-name policy** set to **Skip** (the default), retries skip already-uploaded files; **Overwrite** (`-ow`) replaces them, and **Auto-rename** uploads alongside existing files. When a workflow step configures automatic retries, rust-srec passes `-retry 0` (unless your extra arguments set `-retry`) and defers retries to the workflow schedule.
- **Limits & concurrency**: `aliyunpan` uploads run one process at a time independently of BaiduPCS-Go (so an Aliyun Drive upload and a Baidu Netdisk upload can run concurrently under **Max Uploads** while two Aliyun Drive uploads serialize). Avoid running external `aliyunpan` commands against the same `ALIYUNPAN_CONFIG_DIR` during active uploads or login; while an upload is running, the account card stays responsive by reading local config metadata and marks the account as busy.

### CloudDrive2 (`clouddrive2`) {#clouddrive2-clouddrive2}

The `clouddrive2` processor uploads recordings to any drive mounted in CloudDrive2, such as a 115, 123 or Quark drive, through CloudDrive2's own API. Nothing has to be installed next to rust-srec, but CloudDrive2 must be running, signed in to its account and reachable from the rust-srec server. Add it as an **Upload (CloudDrive2)** step, or start from the built-in preset of the same name. This step has so far been tested only against a simulated CloudDrive2 server; if it misbehaves with yours, please [report it](../operations/support.md#getting-help).

| Key | Description | Default |
|-----|-------------|---------|
| `destination_root` | **Destination Folder**: the folder to upload into. It starts with the drive's name as CloudDrive2 shows it, such as `/115/Recordings/{streamer}/%Y-%m`, and supports the same [placeholders](./filenames.md#pipeline-destination-placeholders) as the other upload steps. Required: a step without it fails. | none (the built-in preset uses `/115/Recordings/{streamer}/%Y-%m`) |
| `time_anchor` | **Date placeholder anchor**: the time the time placeholders use, `job_created` or `session_start` (the stream's start, or the job's creation time when the job has none). | `job_created` |
| `max_retries` | **Max Attempts**: upload attempts per job run, from `1` to `10`. Ignored when the workflow step sets its own retries above `1`. | `3` |
| `remove_source_after_upload` | **Delete local files after upload**: deletes each local file once CloudDrive2 confirms its upload. Skipped files are kept. | `false` |

- **Connect CloudDrive2**: create an API token in CloudDrive2's settings. Then open any CloudDrive2 preset or step, enter the **Server URL** (the address CloudDrive2 is reached at, such as `http://192.168.1.10:19798`; CloudDrive2 uses port 19798 by default) and the **API Token** on the **CloudDrive2 Connection** card, and click **Connect**. The connection is saved only when CloudDrive2 answers and accepts the token, and every CloudDrive2 step shares it. The card then shows **Connected**, or what is wrong, such as **Not signed in** when CloudDrive2 is signed out of its account. The token is [stored on the server](../operations/security.md#secrets-and-files) and never shown again; to change the server or token, click **Disconnect** and connect again. Configuration backups do not include the connection, so connect again after restoring one on a new installation.
- **API token**: use a token without a root-directory restriction; tokens limited to one folder are untested, and the card warns about them. Allow the token to upload files, list files, create folders, view and manage transfer tasks, and receive push messages. When some of these look missing, the card lists them and each upload attempt notes them in the job log; this is only a hint. If CloudDrive2 refuses something an upload cannot do without, the step fails without retrying and names what to allow. Without access to transfer tasks, uploads still run, but rust-srec can then neither clear transfers left over from an earlier attempt nor check the transfer list when it misses CloudDrive2's report.
- **Destination and existing files**: the first folder of the destination is the drive. It must already be added in CloudDrive2 and be writable; the step never creates it, and fails without retrying when it is missing or read-only. Folders below it are created as needed. Every file goes straight into the destination folder, so two inputs with the same file name are rejected before uploading. Existing remote files are never replaced: a file with the same name and size counts as already uploaded and is skipped, keeping its local file, while a file with the same name but a different size, or a folder of that name, fails that file and later attempts do not retry it. Rename or remove the remote file to upload it.
- **Instant upload**: when the target drive supports instant upload, CloudDrive2 first asks rust-srec for the file's hashes, so a file the drive already holds finishes without its data being sent, and the job log notes an instant upload. Reading a large recording to compute the hashes can take minutes; the job shows **Preparing…** meanwhile.
- **When a file counts as uploaded**: when CloudDrive2 reports that its upload finished, not when rust-srec has sent the last byte. Only then can **Delete local files after upload** remove the local file. If the connection to CloudDrive2 drops, rust-srec reconnects and the upload carries on. If it missed the finish report meanwhile, it checks CloudDrive2's transfer list and the destination folder: a transfer listed as finished whose file is on the drive with the local size counts as uploaded, but a file found on the drive after CloudDrive2 stopped listing its transfer is reported as skipped, and its local file is kept even with **Delete local files after upload** on. Anything less certain fails the file for a later attempt.
- **Retries and concurrency**: files upload one after another. Retries (in-run, workflow and manual) skip files already confirmed on the same CloudDrive2 server, so only unconfirmed files are sent again. A transfer that fails in CloudDrive2 is tried again by the next attempt; one you cancel in CloudDrive2, or a file type CloudDrive2 ignores, fails without retrying; and a transfer that makes no progress for 30 minutes fails, unless CloudDrive2 shows it queued or paused. When an upload fails or its job is cancelled, rust-srec cancels the transfer in CloudDrive2. Only one CloudDrive2 upload job runs at a time: other CloudDrive2 jobs stay queued, shown as queued uploads in the top bar, and their timeout starts only when they start running. CloudDrive2 uploads count toward **Max Uploads** and run independently of Baidu Netdisk and Aliyun Drive uploads.
- **Limits**: the step always connects directly, without a proxy (see [Upload proxy](#upload-proxy)). HTTPS with a self-signed certificate is not supported; a path in the **Server URL**, such as one a reverse proxy adds, is kept. The saved connection gives this installation its own identity in CloudDrive2, so two rust-srec instances that share a copied database, such as a restored copy running beside the original, must not upload to the same CloudDrive2 server at the same time: they would keep disconnecting each other. On the copy, click **Disconnect** and then **Connect** to give it an identity of its own. CloudDrive2 versions without remote upload support fail the step with a message asking you to update CloudDrive2.
- **Without this step**: CloudDrive2 can also serve its drives over WebDAV, which the rclone step can upload to. There a file counts as uploaded as soon as CloudDrive2 has it in its cache, before it reaches the drive, so keep the local files in that setup: use rclone's `copy` operation and no **Delete** step after it.

### Create STRM (`strm`) {#strm}

The `strm` processor writes one `.strm` file for each video or audio file it receives. A `.strm` file holds a single link, which a media server such as Jellyfin, Emby or Kodi plays in place of a local file, so a recording you uploaded to cloud storage still shows up in your library. Each file is named after the recording (`part.mp4` becomes `part.strm`) and replaces an existing file of that name.

```json
{
  "destination": "/media/strm/{streamer}/%Y-%m-%d",
  "content": "https://media.example.com/recordings/{streamer}/%Y-%m-%d/{filename}",
  "time_anchor": "session_start",
  "copy_companions": true
}
```

- **Adding the step**: there is no built-in preset, because the link depends on your own server. Under **Post-processing → Action presets**, click **Create Preset** and choose **Create STRM**. The preset then appears in the **Step Library** when you edit a workflow or a post-processing stage.
- **Destination and link**: `destination` is the folder the `.strm` files are written to, and `content` is the link written into each one: a URL, or a path on a mounted drive. Both support the [pipeline destination placeholders](./filenames.md#pipeline-destination-placeholders). `content` also supports `{filename}` (`part.mp4`), `{stem}` (`part`) and `{ext}` (`mp4`) of the file the link is for. Missing folders are created.
- **Matching the upload**: rust-srec cannot check that the link points at the uploaded file, so write `content` to mirror the upload step's `destination_root`. Time tokens use the stream's start by default (`time_anchor`: `session_start`), but upload steps default to the time their own job was created, which can fall on another day. When the upload folder has time tokens, set `time_anchor` to `session_start` on the upload step too; [a warning](../concepts/pipeline.md#editing-warnings) points out a workflow where the dates can differ. An rclone or rship step that uploads files from several folders at once keeps their sub-folders under `destination_root`, which a link built from `{filename}` alone does not follow.
- **Percent-encoding**: in a link that starts with `http://` or `https://`, every inserted value (streamer, title, file name and so on) is percent-encoded so that spaces, `#`, `?` and non-ASCII characters form a valid URL. In any other link, such as a path on a mounted drive, the values are written as they are. The text you type in the template is written as it is, apart from time tokens: write a literal `%` as `%%` where it would otherwise read as one, as in `%d6`.
- **Links a media server can open**: use an `http(s)` link for Jellyfin. Since version 10.11.7 it ignores `.strm` files that hold a path, so for a mounted drive add the mounted folder itself to your Jellyfin library instead.
- **AList and OpenList**: they reject `/d/` links without a signature while **Sign all** is on, which is their default, so connect the server once and rust-srec signs those links. Open any STRM preset or step, click **Connect a server** on the **AList / OpenList Link Signing** card, and enter the **Server URL** and the **API Token**. The URL must be the address your links start with, up to `/d/`, and rust-srec must be able to reach it; it connects directly, without a proxy. The token is under **Settings → Other → Token** on the server (a login token does not work). The connection is saved only if the server confirms the token, and every STRM step uses it. From then on, `http(s)` links that start with the server URL followed by `/d/` get a `sign` parameter that never expires; all other links stay as they are.
- **Signed links and the token**: the token gives full admin access to the server and is [stored in the database](../operations/security.md#secrets-and-files). The `.strm` files contain only signatures, but anyone who can read one can download that recording. Resetting the token on the server invalidates every existing signature: connect again with the new token, then run the step again to replace the `.strm` files.
- **Thumbnails and chat**: with `copy_companions`, the image, chat (`.xml`) and subtitle (`.ass`) files the step receives are copied into `destination` under their own names, replacing files of the same name; empty files are not copied.
- **Outputs**: every file the step receives goes on to the next step. The `.strm` files and the copies are not handed on, so a later upload or delete step never touches them.
- **Position in a workflow**: put the step after an upload in `copy` mode, as in `rclone → strm → delete`, so that links are written only for uploaded files. An upload in `move` mode, or one with **Delete local files after upload** on, does not hand on the files it removed, so there the step has to come before the upload, and the link exists before the upload has finished. The step does not open the media file, only its name.
- **Files with the same name**: when a video and an audio file differ only in their extension, only the video gets a `.strm` file, and the job lists the audio file as skipped. **Extract audio** adds `_audio` to the name by default, so its files get their own `.strm` files. When several videos share a name, such as `part.flv` and `part.mp4`, their `.strm` files keep the extension (`part.flv.strm` and `part.mp4.strm`), so a media server no longer matches a thumbnail or chat file named `part` to them. Two inputs with exactly the same file name, from different folders, fail the step and nothing is written.
