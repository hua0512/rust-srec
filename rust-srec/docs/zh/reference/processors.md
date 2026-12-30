# 操作参考

编辑工作流或操作预设时选择操作。工作流 JSON 和 API 把操作称为处理器（processor），并以下表中的处理器 ID 标识。完整示例见[设置后处理](../concepts/pipeline.md)。

## 内置操作 {#内置处理器-processors}

每个后处理步骤运行一个操作：

| 处理器 ID | 操作 | 功能 | 核心参数 |
|----------|------|------|---------|
| `remux` | **转换** | 更改容器格式，也可选择重新编码 | `format`, `video_codec`, `audio_codec`, `crf`, `preset`, `hwaccel`, `hwaccel_device`, `start_time`, `duration`, `end_time`, `include_recording_metadata`, `remove_input_on_success` |
| `merge` | **合并** | 使用 FFmpeg `concat` 解复用器将同编码录制分段无损拼接为一个视频 | `format`, `output_path`, `faststart`, `overwrite`, `remove_input_on_success`, `passthrough_non_video`, `extra_args` |
| `danmaku_factory` | **弹幕转字幕** | 内置将弹幕 XML 转换为 ASS 字幕（通过 `binary_path` 或 `DANMAKU_FACTORY_PATH` 调用外部 DanmakuFactory 程序 **已弃用**，将在后续版本移除） | `resolution_mode`, `width`, `height`, `font_name`, `font_size`, `bold`, `opacity`, `outline`, `shadow`, `display_area`, `scroll_time`, `scroll_speed`, `density`, `block_modes`, `show_msgbox`, `stat_modes`, `binary_path`（已弃用）, `args`, `extra_args`, `delete_source_xml_on_success` |
| `ass_burnin` | **弹幕压制** | 将 ASS 字幕硬烧录进对应的视频（官方 Docker 镜像已预装 `fontconfig` 与 `fonts-wqy-microhei` 提供中文自动回退） | `match_strategy`, `video_codec`, `video_bitrate`, `crf`, `preset`, `hwaccel`, `hwaccel_device`, `fonts_dir`, `output_options`, `delete_source_videos_on_success` |
| `thumbnail` | **缩略图** | 从视频中提取画面作为图片。`filename_suffix` 会加在视频文件名之后；如果有多个步骤为同一个视频生成缩略图，请分别设置不同的后缀 | `timestamp_secs`, `width`, `quality`, `preserve_resolution`, `filename_suffix` |
| `audio_extract` | **提取音频** | 提取音轨 | `format`, `bitrate`, `sample_rate`, `channels`, `output_path` |
| `compression` | **归档** | 将文件打包为 ZIP 或 tar.gz 归档 | `format`, `compression_level`, `output_path`, `overwrite`, `preserve_paths` |
| `rclone` | **上传** | 云端同步 | `destination_root`, `config_path`, `operation`, `time_anchor`, `max_retries`, `bwlimit`, `bwlimit_file`, `transfers`, `checkers`, `tpslimit`, `tpslimit_burst`, `multi_thread_streams`, `multi_thread_cutoff`, `args`, `proxy_route` |
| `rship` | **上传** | 通过 [rship](https://hua0512.github.io/rship/) 进行支持崩溃续传的多云传输 | `destination_root`, `binary_path`, `config_path`, `state_dir`, `operation`, `time_anchor`, `max_retries`, `bwlimit`, `transfers`, `adaptive`, `part_concurrency`, `chunk_size`, `max_buffer_mem`, `tpslimit`, `drive_stop_on_upload_limit`, `checksum`, `strict_source`, `args`, `proxy_route` |
| `baidupcs` | **上传** | 通过 BaiduPCS-Go 上传到百度网盘 | `destination_root`, `binary_path`, `config_dir`, `policy`, `norapid`, `max_retries`, `remove_source_after_upload`, `time_anchor`, `args`, `proxy_route` |
| `aliyunpan` | **上传** | 通过 [aliyunpan](https://github.com/tickstep/aliyunpan) 上传到阿里云盘 | `drive`, `drive_id`, `destination_root`, `binary_path`, `config_dir`, `policy`, `norapid`, `parallel`, `block_size_kb`, `timeout_secs`, `max_retries`, `remove_source_after_upload`, `time_anchor`, `args`, `proxy_route` |
| `clouddrive2` | **上传** | 通过 CloudDrive2 自身的 API 上传到它挂载的任意云盘 | `destination_root`, `time_anchor`, `max_retries`, `remove_source_after_upload` |
| `copy_move` | **复制或移动** | 复制或移动本地文件 | `operation`, `destination`, `time_anchor`, `overwrite`, `exclude_patterns` |
| `strm` | **生成 STRM** | 为每个视频或音频文件生成一个 `.strm` 链接文件，让媒体服务器直接从网盘播放 | `destination`, `content`, `time_anchor`, `copy_companions` |
| `metadata` | **写入元数据** | 使用 FFmpeg 将元数据标签写入媒体文件。所有标签都支持 `{streamer}`、`{title}`、`{platform}` 和时间占位符（如 `%Y-%m-%d`），时间取直播开始时间 | `title`, `artist`, `date`, `album`, `comment`, `custom`, `remove_input_on_success` |
| `delete` | **删除** | 删除它收到的文件，即其所依赖步骤的输出。在 **直播结束** 阶段，除非开启 `include_paired_outputs`，否则会保留 **分段 + 弹幕** 阶段生成的文件 | `max_retries`, `retry_delay_ms`, `include_paired_outputs` |
| `execute` | **运行命令** | 运行程序或自定义 Shell 命令 | `program`, `args` 或 `command`, `input_kinds`, `scan_output_dir`, `scan_extension` |

基于 FFmpeg 的操作在设置了 `FFMPEG_PATH` 时使用该路径，调用外部工具的操作读取各自的[路径变量](./environment.md#外部工具)。

### 硬件加速编码 {#hardware-encoding}

**转换**（`remux`）和 **弹幕压制**（`ass_burnin`）均支持 CPU 软件编码（含 `libx264`、`libx265`、`libvpx-vp9`、`libaom-av1` 和 `libsvtav1`）以及各主流 GPU 平台的硬件加速编码：

| 硬件加速（`hwaccel`） | 硬件编码器（`video_codec`） | 质量参数 | 说明 |
|-----------------------|-----------------------------|----------|------|
| `cuda`（NVIDIA） | `h264nvenc`、`hevcnvenc`、`av1nvenc`（兼容 `*_nvenc`） | `-rc vbr -cq`（未设码率时自动加 `-b:v 0`；0–51，AV1 为 0–63，越小越好） | 使用 `p1`–`p7` 预设（旧版 `ll`/`hq` 等预设会自动转换为 FFmpeg 8.x 的 `p1`–`p7` + `-tune`），无 CPU 滤镜缩放时使用 `scale_cuda`。 |
| `qsv`（Intel） | `h264_qsv`、`hevc_qsv`、`av1_qsv`、`vp9_qsv` | `-global_quality`（1–51，越小越好） | 支持 `veryfast`–`veryslow` 预设与 `scale_qsv`，Linux 下可通过 `hwaccel_device` 指定渲染节点。 |
| `vaapi`（Linux Intel / AMD） | `h264_vaapi`、`hevc_vaapi`、`av1_vaapi`、`vp9_vaapi` | H.264/HEVC 用 `-qp`，AV1/VP9 用 `-rc_mode CQP -global_quality`；同时设置了 `video_bitrate` 时自动切换为 QVBR | 自动初始化 `/dev/dri/renderD128`（可用 `hwaccel_device` 覆盖），遇到 `fps`、`subtitles` 等 CPU 滤镜后自动通过 `format=nv12\|vaapi,hwupload` 上传显存，并用 `scale_vaapi` 缩放。 |
| `videotoolbox`（macOS） | `h264_videotoolbox`、`hevc_videotoolbox` | `-q:v`（1–100，**越大越好**） | Apple Silicon 支持 `-q:v`；Intel Mac 请改用 `video_bitrate`（设置码率后会自动省略 `-q:v`）。 |
| `d3d11va` / `amf`（AMD） | `h264_amf`、`hevc_amf`、`av1_amf` | `-rc cqp -qp_i/-qp_p`（同时设置了 `video_bitrate` 时改用 `-rc qvbr -qvbr_quality_level`） | 使用 `-quality`（`speed`、`balanced`、`quality`，其中 `av1_amf` 另支持 `high_quality`）。 |
| `vulkan`（跨平台） | `h264_vulkan`、`hevc_vulkan`、`av1_vulkan` | `-rc_mode cqp -qp` | 自动初始化 Vulkan 设备（`hwaccel_device`，如 `0`），通过 `format=nv12\|vulkan,hwupload` 上传显存，并用 `scale_vulkan` 缩放。 |

如果你的 FFmpeg 支持其他编码器（例如 `h264_v4l2m2m` 或 `libopenh264`），也可在 **视频编码** 中选择 **自定义 FFmpeg 编码器…** 手动填写。编辑 **转换** 或 **弹幕压制** 步骤时，Web 界面会自动探测本机 FFmpeg 并为实际可用的硬件加速方式与编码器标出 **可用** 徽标（点击 **硬件加速** 旁的刷新按钮可在更换驱动或设备后重新检测）。在 **弹幕压制** 中，字幕始终在 CPU 上渲染完成后再按需上传至硬件编码器，确保各类显卡都能正常压制 ASS 弹幕。Docker 显卡直通配置参见 [NVIDIA GPU](../getting-started/docker.md#nvidia-gpu) 与 [Intel 与 AMD 显卡](../getting-started/docker.md#intel-and-amd-gpus)。

当工作流步骤未单独配置自动重试时，`rclone`、`rship`、`baidupcs`、`aliyunpan` 和 `clouddrive2` 会在同一次任务运行中重试失败的上传；每次重试都会记入任务日志，任务进度和顶栏会显示当前是第几次尝试。当工作流步骤将 `retry.max_attempts` 设为大于 `1` 时，每次任务运行仅尝试一次，将重试交给工作流步骤的退避计划，以便在较长等待期间释放上传名额。`rclone` 和 `rship` 遇到限流或配额不足时也会立即停止本次运行内的剩余重试；遇到配置错误、凭据失效或过期、同步冲突或路径不存在等永久性错误时会直接失败而不再重试。

### 删除源文件前的检查 {#source-check}

**转换**、**合并**、**弹幕压制** 和 **写入元数据** 可以在新文件生成后删除源文件（对应选项为 `remove_input_on_success`，`ass_burnin` 则为 `delete_source_videos_on_success` 和 `delete_source_ass_on_success`）。FFmpeg 跳过录像中的损坏部分后仍可能报告成功，因此这些步骤会先将新文件与源文件进行比对。未启用这些选项时不会检查。

| 检查结果 | 处理方式 |
| --- | --- |
| 新文件内容完整 | 删除源文件。 |
| 新文件缺少内容，源文件无法完整读取，或 FLV、MPEG-TS 源文件有损坏 | 步骤失败并保留源文件。新文件会被丢弃，后续步骤不会用到它。 |
| 无法确定结果，例如缺少 `ffprobe`，或它报告 MKV 源文件有错误 | 保留源文件，并在任务日志中说明原因。新文件会保留，后续步骤继续执行。 |

- **直接复制的轨道**：从第一个关键帧开始，所有数据包都必须保留。
- **重新编码或截取的轨道**：比较播放时长，超过 1.5 秒的停顿不计入。允许缩短 1 秒再加 0.1%。改变帧率不算缺失；设置了 `start_time`、`duration` 或 `end_time` 时，只比较选定的部分。
- **主动舍弃的轨道**：通过 `map_streams`、`-an`、`-vn` 或将 `audio_codec` 设为 `none` 去掉的轨道不算缺失。其他轨道则算：未设置 `map_streams` 时，FFmpeg 只会保留一条视频轨道和一条音频轨道。此外，FFmpeg 会漏掉录制文件中较晚才开始的轨道；设置了 `map_streams` 或 `-map` 时，检查无法判断你是否需要该轨道，因此会保留源文件。合并时，只要其中一个分段含有这样的轨道，所有分段也都会保留。
- **自定义 FFmpeg 参数和滤镜**：它们可能会有意缩短文件。如果新文件因此比预期短，会保留源文件，步骤继续执行。
- **录像的常见瑕疵**：结尾被截断、因网络问题丢失部分直播分片等情况不影响检查通过。

检查会完整读取一遍源文件和新文件，耗时与复制同样大小的文件相近。检查需要 `ffprobe`（参见[环境变量参考](environment.md)中的 `FFPROBE_PATH`）。

### 合并（`merge`） {#merge-merge}

`merge` 处理器（别名：`concat`、`join`）使用 FFmpeg 的 `concat` 解复用器（`-c copy`，不重新编码）将同一场录播中的多个视频分段拼接为单个文件。它适用于 **直播结束** 阶段，以便同时拿到整场直播的所有分段。

| 配置项 | 说明 | 默认值 |
|--------|------|--------|
| `format` | 输出封装格式扩展名（如 `mp4`、`mkv`、`flv`、`ts`）。留空时沿用首个视频分段的封装格式。 | 首个输入的扩展名 |
| `output_path` | 可选输出路径模板，支持 `{streamer}`、`{title}`、`{platform}` 及时间占位符（如 `%Y%m%d`）。留空时在首个视频分段旁生成 `<首个文件名>_merged.<ext>`。不能与任何源视频路径相同。 | 自动推导 |
| `faststart` | 输出 MP4、MOV 或 M4V 时传入 `-movflags +faststart`，便于边下载边播放。 | `true` |
| `overwrite` | 目标路径已存在文件时覆盖写入；设为 `false` 时若目标已存在则步骤失败。 | `true` |
| `remove_input_on_success` | 合并后的视频[通过检查](#source-check)后，删除被合并的源视频分段。 | `false` |
| `merge_chat` | 同时将各分段的 `.xml` 弹幕文件合并为一个，放在合并后的视频旁。参见[合并弹幕](#merged-chat)。 | `true` |
| `delete_source_xml_on_success` | 合并后的弹幕文件包含全部内容后，删除各分段的弹幕文件。 | `false` |
| `passthrough_non_video` | 将附带的非视频文件（合并后的 `.xml` 弹幕、`.ass` 字幕或 `.jpg` 缩略图）连同合并后的视频一起传递给下游步骤。 | `true` |
| `extra_args` | 附加在输出路径之前的额外 FFmpeg 参数。 | `[]` |

视频会按会话清单中的录制分段顺序排序（前面的步骤生成的版本，例如转换或写入元数据后的副本，会按文件名识别其对应分段），清单外的视频按原输入顺序排在后面。如果 **分段 + 弹幕** 阶段为某个分段生成了视频（例如压制了弹幕的副本），`merge` 会使用该视频，并忽略该分段的其他视频：既不传递给下游步骤，也不会删除。若该阶段为同一分段生成了多个视频，则使用第一个。

由于 `-c copy` 不会重编码，`merge` 会先用 `ffprobe` 检查每个分段能否与第一个分段拼接。出现以下情况时不会合并：

- 某个分段含有第一个分段没有的音频或视频轨道；
- 视频或音频编码、音频采样率或 AAC 规格发生变化；
- HEVC 编码参数发生变化（例如切换分辨率），且该分段没有在视频数据中重复携带这些参数；
- 只有部分分段是 MPEG-TS 文件；
- 各分段的轨道顺序或时间基准不同，且没有任何一个分段是包含全部轨道的 MP4 文件。

如果其中有这样的 MP4 文件，`merge` 会先把轨道顺序或时间基准不同的分段复制为与其一致的临时 MP4 文件，例如只有部分分段压制了弹幕，或帧率发生了变化时。此过程不会重编码，但在合并结束前，输出目录所在磁盘需要有足够空间存放这些副本。

如果 **分段 + 弹幕** 阶段生成的视频无法拼接（例如某个分段没有弹幕、因此没有压制后的副本，且录制时使用了其他编码），`merge` 会改为尝试各分段自己的录像。如果这些录像可以拼接，就合并它们，并将未能使用的视频传递给下游步骤。

如果都无法拼接，任务会以 **已完成 · 无需处理**（`tracks_differ`）结束，日志会写明是哪个分段以及原因。即使启用了 `remove_input_on_success` 也会保留所有分段，并将输入透传给后续步骤。如需得到单个文件，请先将各分段重编码为相同格式。第一个分段有音频时，后面没有音频的分段仍可合并。如果无法检查分段（例如缺少 `ffprobe`），仍会合并，但会保留源文件。

如果整场会话只有一个视频分段，`merge` 不会启动 FFmpeg：任务会以 **已完成 · 无需处理**（`single_input`）结束，保留原文件不动（即使启用了 `remove_input_on_success` 也不会删除它），并将输入透传给后续步骤。

#### 合并弹幕 {#merged-chat}

合并后的弹幕文件与合并后的视频同名，例如 `part_merged.mp4` 旁的 `part_merged.xml`，播放器可以将两者一起加载。如果该名称已被某个分段的弹幕文件占用，则会再加上 `_merged`。各分段的弹幕、礼物、醒目留言和上舰记录会移到它们在合并后视频中的对应时间，其余内容与录制时一致。某个分段的视频结束后才收到的消息，会出现在下一个分段开始的位置。

下游步骤会收到合并后的弹幕文件，而不再是各分段的弹幕文件。各分段的文件仍保留在磁盘上，除非开启 `delete_source_xml_on_success`；删除后，将无法再从录播页面打开各分段的弹幕。没有弹幕的分段仍会计入后续分段的时间。字幕（`.ass`）不会合并：如需合并后视频的字幕，请在 `merge` 之后运行 **弹幕转字幕**。

弹幕出现问题时，视频仍会照常合并。如果某个分段的时长未知（例如缺少 `ffprobe`）、所有弹幕文件都无法读取，或合并后的文件已存在且 `overwrite` 为 `false`，则会保留各分段的弹幕文件，并在日志中写明原因。如果只有部分内容无法读取，则会合并其余内容，并保留各分段的文件。

### 弹幕转字幕（`danmaku_factory`） {#danmaku-factory}

`danmaku_factory` 处理器（别名：`danmu_to_ass`、`danmu`）使用内置 Rust 引擎直接将弹幕 XML 转换为 `.ass` 字幕。针对同一位主播在不同分段切换横屏（如游戏）与竖屏（如户外）的情况，可通过 **画布分辨率**（`resolution_mode`）控制每个分段的 ASS 画布尺寸（`PlayResX` × `PlayResY`）：

| 取值 | 说明 |
|------|------|
| `match_aspect` | 识别对应分段视频的横竖屏与宽高比（自动考虑像素宽高比与旋转元数据），并将短边对齐到回退基准（默认 `1080`）。例如 `1280×720` 与 `1920×1080` 均映射为 `1920×1080`，`720×1280` 与 `1080×1920` 均映射为 `1080×1920`，使 720p、1080p 与 4K 画面上的字号和描边比例保持一致。 |
| `match_video` | 识别对应分段视频的实际显示像素分辨率（含像素宽高比与旋转修正），直接写入字幕画布尺寸。 |
| `fixed` | 始终使用静态配置的 `width` × `height`（默认 `1920×1080`），不探测视频分辨率。 |

未设置 `resolution_mode` 时，如果 `width` 与 `height` 均留空（且 `args` 与 `extra_args` 均未指定分辨率参数），默认采用 `match_aspect`；如果手动填写了 `width` / `height` 或传入了分辨率参数，则默认沿用 `fixed`。当 `extra_args` 已显式同时指定宽高（如 `-r 1600x900`）时，将直接跳过视频探测。

对于常见的 FLV、MP4/M4V/MOV/fMP4 与 MPEG-TS/M2TS 录像，处理器优先使用内置纯 Rust 解析器直接读取分辨率，无需安装 FFmpeg 或 FFprobe；其他容器（如 MKV、WebM、AVI）会自动回退到 FFprobe（读取 `FFPROBE_PATH`）。

在 **分段 + 弹幕** 和 **直播结束** 阶段，处理器会优先按会话配对清单查找当前分段对应的视频（重封装或衍生文件如 `_remux`、`_meta` 会按主文件名匹配），其次在任务输入中按主文件名匹配；在 **每个分段** 阶段，会自动查找磁盘上同目录同主文件名的视频文件。找不到对应视频时直接回退到 `width` × `height`（默认 `1920×1080`）；探测失败或非内置容器缺少 FFprobe 时会记录警告并同样回退。只要最终画布尺寸不同于 `1920×1080`，且未在 `args` 或 `extra_args` 中自定义留言框尺寸或位置，默认的醒目留言与礼物消息框也会自动适配竖屏与较小画布。

### 上传代理 {#upload-proxy}

每个 `rclone`、`rship`、`baidupcs` 和 `aliyunpan` 步骤都可以在 **代理**（`proxy_route`）中选择连接方式：**继承**（默认）跟随全局 **默认代理**，也可以为该步骤选择 **直连**、**系统代理** 或某个[已保存的代理](../concepts/configuration.md#saved-proxies)。上传的目标是云存储而不是平台，因此平台、模板和主播的代理设置不适用于上传。这些工具从环境变量读取代理：**直连** 时启动它们不带任何代理变量，**系统代理** 时沿用服务器的变量，已保存的代理则以 `HTTP_PROXY` 和 `HTTPS_PROXY`（对 `rship` 同时设置 `RSHIP_PROXY`，含登录信息）传入。`http`、`https`、`socks5` 和 `socks5h` 代理均可使用。连接方式在任务开始时确定；所选的已保存代理被删除后，任务会失败而不会改为直连。仍被操作预设或后处理步骤使用的已保存代理不能删除，其密码在任务日志和工具输出中会被隐藏。BaiduPCS-Go 与 Aliyunpan 预设账号卡片上的登录、切换网盘和容量查询跟随默认代理，BaiduPCS-Go 上传过程中的自动重新登录使用该步骤的代理；退出登录等只修改本地状态的命令不使用代理。

选择 **系统代理** 以外的方式时，工具自身的代理设置不能覆盖它。rclone 会忽略环境变量 `RCLONE_HTTP_PROXY`，`rship` 也会忽略宿主机环境变量 `RSHIP_PROXY`；**额外参数** 中含有 `--http-proxy`（rclone）或 `--proxy`（rship）的步骤会失败。对 rclone 和 `rship` 而言，步骤的代理仅适用于通过 HTTP 连接的远程存储（如大多数云存储）；SFTP、FTP 等非 HTTP 远程存储以及本地存储不经由该代理（对 rclone 而言，这类远程存储沿用其在 rclone 配置文件中各自的代理选项）。BaiduPCS-Go（`config set -proxy`）和 `aliyunpan`（`aliyunpan_config.json` 中的 `"proxy"` 字段）均会优先使用其自身配置中设置的代理，因此在清除该设置之前，步骤、登录或容量查询都会失败；账号卡片仍会显示已登录的账号以及无法读取容量的原因。

`clouddrive2` 步骤没有 **代理** 设置：它始终直连 CloudDrive2，既不跟随 **默认代理**，也不读取代理环境变量。CloudDrive2 自身如何连接各个云盘，需在 CloudDrive2 中设置。

### 执行程序（`execute`） {#execute-execute}

在预设编辑器或工作流步骤的配置对话框中，通过 **执行模式** 选择 **Shell 命令** 或 **程序和参数**。已有 Shell 命令会保持原样，以 Shell 模式打开。切换模式会清空原有命令或程序及参数；输出扫描设置由两种模式共用并保留。

在程序模式下，在 **程序** 中填写可执行文件，按顺序使用 **添加参数** 逐项输入。每个文本框代表一个完整参数，可包含空格、引号、换行或空字符串。删除文本框才会省略该参数；留空会传入空参数。保存时只包含所选模式的字段。

使用 `program` 和 `args` 可以直接运行可执行程序，无需经过 Shell：

```json
{
  "program": "ffmpeg",
  "args": ["-nostdin", "-n", "-i", "{input}", "-c", "copy", "/recordings/converted/{streamer}_%Y%m%d_%H%M%S.mp4"],
  "scan_output_dir": "/recordings/converted",
  "scan_extension": "mp4"
}
```

工作流步骤不会收到输出路径，因此 `{output}`、`{outputN}` 和 `{outputs_json}` 在工作流中为空。请在参数里指定文件名，并设置 `scan_output_dir`（支持相同的占位符），新文件就会传递给下一步：命令开始前目录中不存在、且在命令开始后修改过的文件即为该步骤的输出。未设置扫描目录时，输入会原样传递。该步骤的文件大小指标和成功输入列表覆盖命令收到的所有输入及检测到的所有输出；扫描目录无法读取时，步骤会失败，而不是报告没有输出。

在 **每个分段** 中，命令会对每个录制文件各运行一次，开启 **录制弹幕** 时也包括弹幕文件。如果命令只适用于部分文件，请在 **处理哪些文件**（`input_kinds`，可包含 `video`、`audio`、`chat`、`subtitle`、`image`、`archive` 和 `other`）中选择。这样占位符中只会有这些类型的文件，其他文件会直接传给下一步；如果没有收到这些类型的文件，命令就不会运行。未设置时，命令会收到所有文件，即使没有任何文件也会运行，例如排在 **删除** 步骤之后时。

`program` 是 `PATH` 中的固定可执行程序名或可执行文件路径，不展开占位符。`args` 中每一项都是一个参数，空字符串也会保留。参数支持与 `command` 相同的文件、元数据、JSON 数组和时间占位符。在 **分段 + 弹幕** 和 **直播结束** 阶段中，`{manifest_json}` 展开为会话配对的 JSON（按分段记录每个视频对应的弹幕文件；在 **直播结束** 阶段中，还会用 `paired` 列出 **分段 + 弹幕** 阶段为该分段生成的文件）；其他阶段中展开为 `null`。插入的取值保持原样：引号、空格、Shell 运算符、环境变量引用及取值内的其他占位符都不会被解释。不要在参数外额外添加 Shell 引号。被调用的程序仍会按自身规则解释选项。

省略 `args` 表示不传入参数。`program`（可带 `args`）与 `command` 只能选择一种，混用会使步骤失败。在 Windows 上，`program` 拒绝 `.bat` 和 `.cmd` 文件，因为 Windows 会隐式通过 Shell 运行它们；批处理脚本请使用 `command`。两种模式均保留输出目录扫描、管道输出处理、超时和进程清理行为。

Shell 语法取决于服务器的操作系统，与浏览器的操作系统无关。例如，`ffmpeg -nostdin -n -i {input} -c copy {input}.mp4` 使用固定原生可执行程序及占位符参数；服务器已安装 FFmpeg 时，该示例符合两个平台所支持的模板语法。

不含已识别占位符的命令模板保持原有 Shell 行为。一旦包含占位符，模板编译器只接受明确限定的语法，并通过进程内局部绑定安全传递替换后的数据。占位符只能出现在普通参数或文件重定向目标中，命令名本身必须固定。无法识别或索引越界的占位符会按字面文本保留。不带引号的空占位符不会生成任何参数，放在引号内的空占位符则会保留为空参数；若重定向目标展开后为空，会在启动前报错。

| 含占位符的模板 | 支持的语法结构 |
| --- | --- |
| POSIX | 不带引号、单引号和双引号包裹的参数片段；`;`、LF 换行、`&&`、`\|\|`、管道（`\|`）、`<`、`>`、`>>`，以及如 `2>&1` 这类字面写明的文件描述符重定向 |
| Windows | 固定的原生可执行程序名或路径；带引号或不带引号的参数片段；`&`、`&&`、`\|\|`、文件重定向及字面写明的文件描述符重定向。原生命令前后可衔接不含占位符的 `echo` 和 `ver` 子命令。 |

含占位符的模板会在启动前拒绝以下语法：命令替换、算术展开、参数展开、here-document、命令分组、前置变量赋值、命令名展开（包括 POSIX 花括号展开）以及嵌套调用的 Shell 包装命令。

在 Windows 上，还会额外拒绝管道、多行模板、批处理脚本、含占位符的内置命令、模板中的字面 `%`/`!`/`^` 字符、替换结果中的控制字符，以及含义模糊的字面引号与反斜杠组合。上述模板字符限制在引号内同样生效；如需传递这类内容，请改用 `args` 参数列表或由占位符值提供。

在 Windows 上，系统会先拼装出完整参数，再按常见 C 风格及 Shell32 解析器通用的反斜杠转义引号规则进行编码。如果被调用的程序使用自定义参数解析器，则必须兼容该编码规则；请遵循目标程序的参数或数据接口规范。重定向文件名使用独立规则，不能包含双引号。

Windows 上含占位符的命令要求使用常规原生可执行文件路径（拒绝通配符程序名和 `\\?\` 扩展路径），且总长度不得超过 Windows `cmd.exe` 的 8,191 字符限制。遇到 `{inputs_json}` 或 `{manifest_json}` 等大型 JSON 数组时，请改用 `program` 和 `args`（或通过文件传递数据）。

不支持的形式请改用 `program` 与 `args`，或调用具备明确参数/数据接口的固定脚本。不要将外部来源或不可信的值直接传入目标程序的代码或表达式参数中——被调用程序仍会按自身规则解析选项。

### 归档（`compression`） {#归档-compression}

`compression` 处理器把输入文件打包成一个归档文件。它不会重新编码媒体，文件按原样放入归档。

| 配置项 | 说明 | 默认值 |
|--------|------|--------|
| `format` | `zip` 或 `targz`（gzip 压缩的 tar） | `zip` |
| `compression_level` | `0`–`9`。`0` 表示不压缩——`zip` 为仅存储条目，`targz` 为不压缩的 gzip 流——对已经压缩过的视频来说通常是更合适的选择。大于 `9` 的值不会被自动截断至上限，而是会使步骤直接失败。 | `6` |
| `output_path` | 要写入的归档路径。省略时根据第一个输入推导：同一目录、同一文件名，把输入的扩展名换成对应格式的扩展名，因此 `/rec/video.flv` 得到 `/rec/video.zip`。如果唯一的输入不是视频，则保留它的扩展名，因此 `/rec/video.xml` 得到 `/rec/video.xml.zip`。 | 自动推导 |
| `overwrite` | 覆盖该路径上已存在的归档。设为 `false` 时步骤会直接失败。 | `true` |
| `preserve_paths` | 在归档内按输入文件的完整路径存放（去掉开头的分隔符）：`/srv/recordings/x/a.mp4` 对应的条目是 `srv/recordings/x/a.mp4`。路径不会相对某个公共前缀截断。设为 `false` 时，所有条目都以文件名平铺在归档根目录。 | `false` |

该处理器支持批量输入，因此一个从依赖步骤收到多个文件的步骤会生成一个包含全部文件的归档。它的输出只有归档路径——输入文件不会被删除，而依赖它的 `delete` 步骤删除的是归档本身，而不是源文件。

两个输入若会存为同一个归档条目（通常是关闭 `preserve_paths` 时来自不同目录的同名文件），会在写入任何归档之前被拒绝。请开启 `preserve_paths` 或重命名其中一个。

ZIP 条目始终按 ZIP64 格式写入，因此单个超过 4 GiB 的录制文件也能正常打包。代价是每个条目多 40 字节，生成的归档仍可用常规 ZIP 工具打开。

### Rship（`rship`） {#rship-rship}

`rship` 处理器通过外部 [rship](https://hua0512.github.io/rship/) 命令行工具将录像传输到云存储或远程存储（Docker 镜像已内置；裸机部署需自行安装，若不在 `PATH` 中可通过 `RSHIP_PATH` 指定路径）。支持 S3 兼容存储（AWS S3、Cloudflare R2、Backblaze B2、MinIO、Wasabi 等）、Google Drive、Google Cloud Storage、OneDrive 与 SharePoint、Azure Blob Storage、Dropbox、WebDAV（Nextcloud、OwnCloud、Alist、Synology NAS、InfiniCloud）、SFTP、`crypt` 加密层及本地目录，具备可控缓冲内存上限（`--max-buffer-mem`）以及基于 SQLite WAL 的断点续传检查点。

- **远程存储配置与状态目录**：使用前需在 `rship` 的 `config.toml` 中配置远程存储（例如在容器内或宿主机执行 `rship auth`、`rship config add` 或 `rship config import-rclone`）。Docker 镜像默认设置 `RSHIP_CONFIG=/app/config/rship/config.toml` 与 `RSHIP_STATE_DIR=/app/config/rship/state`，将配置、OAuth 令牌和分片续传检查点统一保存在挂载的 `/app/config` 卷中；也可在预设中通过 `config_path` 和 `state_dir` 单独覆盖。`config.toml` 中的 `[defaults]` 与 `[profiles.<name>]` 预设同样作用于上传，可在 **额外参数** 中添加 `--profile <name>` 指定。
- **传输模式**：`copy`（默认）和 `sync` 会将本地输入路径原样传递给下游步骤；`move` 仅在远端写入确认后删除本地源文件，且不产生本地输出。`sync` 仅支持批量输入（两个及以上文件），会将这些文件更新为与本地副本一致；批次之外的远端文件不会被删除。
- **重试与并发上限**：每次尝试默认执行单轮传输（`--retries 1`，可通过 `args` 覆盖），已提交的分片由 `rship` 状态库在下次尝试时直接续传。遇到限流或每日上传配额耗尽（包括开启 **达到 Google Drive 每日上传上限时停止** 后触发的 750 GiB 每日上限）时，会立即停止本次运行内的剩余重试以释放上传名额，同时保留工作流步骤的后续计划重试资格。`rship` 与 `rclone`、`baidupcs` 共用 **最大上传数** 限制，并可在该上限内并发运行多个上传任务。建议直接通过 **最大上传数** 控制并发，不要在 `rship` 的 `config.toml` 中将 `max_concurrent_processes` 设得低于 **最大上传数**；否则并发上传等待 `rship` 进程槽位时，前置目录创建（`rship mkdir`）可能触发 60 秒超时。

### 百度网盘（`baidupcs`） {#百度网盘-baidupcs}

`baidupcs` 处理器通过外部 [BaiduPCS-Go](https://github.com/qjfoidnh/BaiduPCS-Go) 命令行工具将录像上传到百度网盘（Docker 镜像已内置；裸机部署需自行安装，若不在 `PATH` 中可通过 `BAIDUPCS_PATH` 指定路径）。

- **登录**：在网页端打开任意 `baidupcs` 预设，通过账号卡片粘贴 Cookie 字符串（推荐）或 BDUSS + STOKEN 登录。凭据交给 BaiduPCS-Go 处理，登录会话保存在它的配置目录（`BAIDUPCS_GO_CONFIG_DIR`）中；卡片同时显示当前账号和网盘容量。勾选 **记住凭据以便自动重新登录** 后，凭据也会保存在服务器上（明文，与平台 Cookie 相同）：登录会话过期时，上传任务会在首次尝试前检查登录状态、并在重试前再补一次登录，无需人工干预。如果自动重新登录被拒绝（通常是修改密码导致已保存的会话令牌失效），会发出高优先级的 `baidupcs_relogin_failed` 通知，并在一小时内暂停后续尝试——失效凭据只产生一条提醒，而不是每个任务都白白请求一次百度。退出登录会一并清除保存的凭据。
- **目标路径**：`destination_root` 支持 `{streamer}`、`{title}` 及时间占位符，始终解析为网盘的绝对路径。不存在的文件夹会在上传时自动创建。
- **重试**：BaiduPCS-Go 的退出码无法反映上传结果，rust-srec 会解析其逐文件输出来判定成败。无论是运行内重试、工作流重试还是手动重试任务，都会保留同一账号与目标目录下已确认上传成功的文件，仅重新上传尚未确认结果的文件；配合默认的 `skip` 策略和秒传检测，部分失败后的重试开销很小。批量上传中部分文件失败时，步骤会失败，并按文件分别记录结果（已上传、已跳过或失败）。由于所有文件都直接放在目标文件夹下，文件名相同的两个输入会在上传前被拒绝。被百度直接拒绝的文件（文件名不合法、超过大小限制、无法读取或容量已满）会记为失败，同一次运行内的后续尝试不会再重新上传。如果所有剩余失败文件都被永久拒绝，工作流步骤会直接失败，不再消耗后续重试次数（若同一批次同时包含永久拒绝和临时失败的文件，后续工作流重试仍会处理剩余失败文件）。大批量文件会拆成多次 BaiduPCS-Go 调用上传，使命令行长度不超过平台限制；上传前的登录检查不会写入任务日志。
- **限制**：单文件超过 128 GB 会被百度拒绝；传输中断后只能从头重传（BaiduPCS-Go v4 已不支持断点续传）。由于该工具的本地状态存储不支持并发写入，上传任务同一时间只运行一个 BaiduPCS-Go 进程；任务运行期间也请勿手动对同一配置目录执行 BaiduPCS-Go 命令。其余上传任务会排队等待当前上传完成，在顶栏中显示为排队中的上传，超时（步骤的 [`timeout_secs`](./workflows.md#按步骤设置重试与超时)，未设置时为 **IO 任务** 超时）从任务开始运行时才计算。百度网盘上传与 rclone、rship 上传一起计入 **最大上传数**，不计入 **最大 IO 任务数**。发送文件前，BaiduPCS-Go 会读取整个文件以检查百度是否已有相同文件（开启 **禁用秒传** 时除外）；大型录制文件可能需要数分钟，期间任务显示 **准备中…**。
- **登录注意事项**：凭据通过标准输入传递而非命令行参数，也不会写入 BaiduPCS-Go 的命令历史；登录成功后仅更新 `pcs_config.json` 中的当前账号条目。登录期间请勿对同一配置目录并发运行外部 `BaiduPCS-Go` 命令——如果配置文件在此期间被外部修改，更新会被拒绝。自定义程序必须兼容 BaiduPCS-Go v4 的交互式标准输入命令接口和 `pcs_config.json` 格式。登录超时时间为 60 秒，粘贴的凭据不能包含换行或 NUL 字符。

### 阿里云盘（`aliyunpan`） {#aliyun-drive-aliyunpan}

`aliyunpan` 处理器通过外部 [tickstep/aliyunpan](https://github.com/tickstep/aliyunpan) 命令行工具将录像上传到阿里云盘（Docker 镜像已内置；裸机部署需自行安装，若不在 `PATH` 中可通过 `ALIYUNPAN_PATH` 指定路径）。

- **OAuth 登录**：在网页端打开任意 `aliyunpan` 预设，在 **阿里云盘账号** 卡片上点击 **登录**。rust-srec 会在隔离的暂存目录中启动 `aliyunpan login`，展示有效期 5 分钟的阿里云盘 OAuth 授权链接（支持直接打开或复制）；在浏览器完成授权后点击 **完成登录**，即可将登录会话安全合并写入 `aliyunpan_config.json`。`aliyunpan` 会自行刷新 OAuth 令牌；当刷新令牌最终过期或被撤销时，上传步骤会直接失败且不再重试，届时在账号卡片上重新登录即可。
- **目标网盘与路径**：可在预设中选择 **账号默认网盘**（`default`）、**备份盘**（`backup`）或 **资源库**（`resource`），也可以在 **高级** 标签页填写 **网盘 ID 覆盖**（`drive_id`），或在账号卡片上直接切换账号默认网盘。`destination_root` 支持 `{streamer}`、`{title}`、`{platform}` 及时间占位符，始终解析为阿里云盘绝对路径；不存在的文件夹会在上传时自动创建。
- **重试与进度**：与 BaiduPCS-Go 类似，`aliyunpan` 的退出码不反映单文件成败，rust-srec 会解析其逐文件标记行和进度条。已确认上传的文件会绑定当前账号、目标网盘、规范化远端路径与本地文件指纹，在运行内重试、工作流重试及手动重试间沿用。默认的 **跳过** 策略（`-skip`）避免重试重复传输；也可选择 **覆盖**（`-ow`）或 **重名时自动重命名**。当工作流步骤配置了自动重试时，rust-srec 会传入 `-retry 0`（除非你的额外参数显式指定了 `-retry`），交由工作流调度重试。
- **并发与限制**：`aliyunpan` 与 BaiduPCS-Go 各自独立串行执行（两者在 **最大上传数** 限制内可以同时运行，但同一时间只运行一个 `aliyunpan` 进程）。上传或登录期间请勿对同一 `ALIYUNPAN_CONFIG_DIR` 并发执行外部 `aliyunpan` 命令；上传进行中时，账号卡片会直接读取本地配置元数据并显示正忙状态，不会卡住界面。

### CloudDrive2（`clouddrive2`） {#clouddrive2-clouddrive2}

`clouddrive2` 处理器通过 CloudDrive2 自身的 API，把录像上传到 CloudDrive2 挂载的任意云盘，例如 115、123 或夸克网盘。rust-srec 这边无需安装额外程序，但 CloudDrive2 必须正在运行、已登录自己的账号，并且 rust-srec 服务器能访问到它。在工作流中添加 **上传 (CloudDrive2)** 步骤即可使用，也可以直接从同名的内置预设开始。该步骤目前只在模拟的 CloudDrive2 服务器上测试过；如果在你的 CloudDrive2 上遇到问题，欢迎[反馈给我们](../operations/support.md#获取帮助)。

| 配置项 | 说明 | 默认值 |
|--------|------|--------|
| `destination_root` | **目标文件夹**：上传到的文件夹，以 CloudDrive2 中显示的云盘名称开头，例如 `/115/Recordings/{streamer}/%Y-%m`，支持与其他上传步骤相同的[占位符](./filenames.md#流水线目标路径占位符)。必填，未填写时步骤会失败。 | 无（内置预设为 `/115/Recordings/{streamer}/%Y-%m`） |
| `time_anchor` | **日期占位符锚点**：时间占位符依据的时间，可选 `job_created` 或 `session_start`（直播开始时间；任务没有直播开始时间时改用任务创建时间）。 | `job_created` |
| `max_retries` | **最大尝试次数**：每次任务运行中的上传尝试次数，取值 `1`–`10`。工作流步骤自身的重试次数设为大于 `1` 时，此项不生效。 | `3` |
| `remove_source_after_upload` | **上传后删除本地文件**：CloudDrive2 确认上传完成后删除对应的本地文件；被跳过的文件会保留。 | `false` |

- **连接 CloudDrive2**：先在 CloudDrive2 的设置中创建一个 API 令牌，再打开任意 CloudDrive2 预设或步骤，在 **CloudDrive2 连接** 卡片中填写 **服务器地址**（即访问 CloudDrive2 所用的地址，例如 `http://192.168.1.10:19798`；CloudDrive2 默认使用 19798 端口）和 **API 令牌**，然后点击 **连接**。只有 CloudDrive2 正常响应并接受该令牌时，连接才会保存；所有 CloudDrive2 步骤共用这一个连接。之后卡片会显示 **已连接**，或者指出问题所在，例如 CloudDrive2 自身未登录账号时显示 **未登录**。令牌[保存在服务器上](../operations/security.md#密钥与文件)，之后不会再显示；如需更换服务器或令牌，点击 **断开连接** 后重新连接即可。配置备份不包含该连接，在新安装上恢复备份后需要重新连接。
- **API 令牌**：请使用没有根目录限制的令牌。限定在某个文件夹内的令牌尚未经过测试，卡片也会对此给出提醒。请为令牌开启上传文件、列出文件、创建文件夹、查看和管理传输任务以及接收推送消息这几项权限。其中某些权限看起来缺失时，卡片会列出它们，每次上传尝试也会在任务日志中提示；这只是参考提示。如果 CloudDrive2 拒绝了上传必不可少的操作，步骤会直接失败且不再重试，并说明需要开启什么权限。没有传输任务相关权限时上传仍会进行，但 rust-srec 既无法清理先前尝试遗留的传输任务，也无法在错过 CloudDrive2 的完成通知时查询传输列表核实结果。
- **目标路径与已有文件**：目标路径的第一级文件夹就是云盘本身，它必须已添加到 CloudDrive2 且可写入。步骤不会创建云盘；云盘不存在或为只读时，步骤会直接失败且不再重试。云盘下的文件夹会按需自动创建。所有文件都直接上传到目标文件夹，因此文件名相同的两个输入会在上传前被拒绝。远端已有的文件永远不会被替换：同名且大小相同的文件视为已上传并跳过，本地文件保留；同名但大小不同的文件或同名文件夹会导致该文件上传失败，后续尝试也不会重试。如需上传，请先重命名或删除远端文件。
- **秒传**：目标云盘支持秒传时，CloudDrive2 会先向 rust-srec 索取文件哈希；云盘中已有相同内容时，文件无需传输数据即可完成，任务日志中会注明秒传。大型录制文件计算哈希可能需要数分钟，期间任务显示 **准备中…**。
- **何时算作上传完成**：以 CloudDrive2 报告上传完成为准，而不是 rust-srec 发出最后一个字节的时刻；只有到这时，**上传后删除本地文件** 才会删除本地文件。与 CloudDrive2 的连接中断时，rust-srec 会自动重连并继续上传。如果期间错过了完成通知，rust-srec 会查询 CloudDrive2 的传输列表和目标文件夹：传输列表显示已完成、且云盘上有大小一致的文件时，算作上传完成；如果 CloudDrive2 已不再列出该传输任务，而云盘上能找到这个文件，则记为已跳过并保留本地文件，即使开启了 **上传后删除本地文件** 也不会删除。凡是无法确定的情况，都会把该文件记为失败，留待下次尝试。
- **重试与并发**：文件逐个上传。无论是运行内重试、工作流重试还是手动重试，都会跳过已在同一 CloudDrive2 服务器上确认上传的文件，只重新发送尚未确认的文件。在 CloudDrive2 中失败的传输会在下次尝试时重新上传；在 CloudDrive2 中被手动取消的传输，或 CloudDrive2 忽略的文件类型，会直接失败且不再重试；传输连续 30 分钟没有进展时也会失败，但 CloudDrive2 显示排队中或已暂停时除外。上传失败或任务被取消时，rust-srec 会一并取消 CloudDrive2 中对应的传输。同一时间只运行一个 CloudDrive2 上传任务：其余 CloudDrive2 任务会排队等待，在顶栏中显示为排队中的上传，超时从任务开始运行时才计算。CloudDrive2 上传计入 **最大上传数**，并与百度网盘、阿里云盘上传各自独立运行。
- **限制**：该步骤始终直连，不经过代理（参见[上传代理](#upload-proxy)）。不支持使用自签名证书的 HTTPS；**服务器地址** 中的路径（例如反向代理添加的路径前缀）会被保留。保存的连接会让本安装在 CloudDrive2 中拥有独立的设备身份，因此两个共用同一份复制数据库的 rust-srec 实例（例如与原实例同时运行的恢复副本）不能同时向同一台 CloudDrive2 服务器上传，否则会不断把对方的连接挤下线。请在副本上点击 **断开连接** 再重新 **连接**，为它分配独立的设备身份。不支持远程上传的旧版 CloudDrive2 会使步骤失败，并提示你更新 CloudDrive2。
- **不使用该步骤的替代方案**：CloudDrive2 也能通过 WebDAV 提供其挂载的云盘，rclone 步骤可以上传到那里。但在这种方式下，文件一旦写入 CloudDrive2 的缓存就算作上传完成，此时它还没有真正传到云盘，因此请保留本地文件：使用 rclone 的 `copy` 模式，且不要在其后添加 **删除** 步骤。

### 生成 STRM（`strm`） {#strm}

`strm` 处理器会为收到的每个视频或音频文件生成一个 `.strm` 文件。`.strm` 文件里只有一行链接，Jellyfin、Emby、Kodi 等媒体服务器会把它当作本地文件播放，因此已经上传到网盘的录像仍然能出现在你的媒体库里。文件以录像命名（`part.mp4` 对应 `part.strm`），同名文件会被直接替换。

```json
{
  "destination": "/media/strm/{streamer}/%Y-%m-%d",
  "content": "https://media.example.com/recordings/{streamer}/%Y-%m-%d/{filename}",
  "time_anchor": "session_start",
  "copy_companions": true
}
```

- **添加步骤**：链接取决于你自己的服务器，因此没有内置预设。请在 **后处理 → 操作预设** 中点击 **创建预设**，选择 **生成 STRM**。之后编辑工作流或后处理阶段时，就能在 **步骤库** 中找到它。
- **目标目录与链接**：`destination` 是存放 `.strm` 文件的目录，`content` 是写入每个文件的链接，可以是 URL，也可以是挂载盘上的路径。两者都支持[流水线目标路径占位符](./filenames.md#流水线目标路径占位符)；`content` 还支持当前文件的 `{filename}`（`part.mp4`）、`{stem}`（`part`）和 `{ext}`（`mp4`）。不存在的目录会自动创建。
- **与上传路径保持一致**：rust-srec 无法确认链接是否指向已上传的文件，请让 `content` 与上传步骤的 `destination_root` 对应。该步骤的时间占位符默认按开播时间展开（`time_anchor` 为 `session_start`），而上传步骤默认使用各自任务的创建时间，两者可能落在不同日期。上传目录用了时间占位符时，请把上传步骤的 `time_anchor` 也设为 `session_start`；如果工作流中两者的日期可能不一致，编辑时会显示[警告](../concepts/pipeline.md#编辑时的警告)。如果一个 rclone 或 rship 步骤一次上传来自多个目录的文件，这些文件会在 `destination_root` 下保留各自的子目录，只用 `{filename}` 拼出的链接就对不上了。
- **百分号编码**：链接以 `http://` 或 `https://` 开头时，所有插入的值（主播名、标题、文件名等）都会进行百分号编码，含空格、`#`、`?` 或中文的名称也能组成合法的 URL。其他链接（例如挂载盘上的路径）则原样写入这些值。模板中你自己输入的文字会原样写入，时间占位符除外：如果某个 `%` 会被当成时间占位符（例如 `%d6`），请写成 `%%`。
- **媒体服务器能打开的链接**：Jellyfin 请使用 `http(s)` 链接。从 10.11.7 版本起，它会忽略内容为路径的 `.strm` 文件；如果录像在挂载盘上，请直接把挂载目录添加到 Jellyfin 媒体库。
- **AList 与 OpenList**：两者默认开启 **签名所有**，会拒绝不带签名的 `/d/` 链接。只需连接一次服务器，rust-srec 就会为这些链接签名：打开任意 STRM 预设或步骤，在 **AList / OpenList 链接签名** 卡片中点击 **连接服务器**，填写 **服务器地址** 和 **API 令牌**。地址必须与链接中 `/d/` 之前的部分一致，并且 rust-srec 能够访问；连接始终直连，不经过代理。令牌在该服务器的 **设置 → 其他 → 令牌** 中（登录令牌无效）。只有服务器确认令牌无误后，连接才会保存；所有 STRM 步骤共用这一个连接。此后，以该地址加 `/d/` 开头的 `http(s)` 链接都会带上永久有效的 `sign` 参数，其他链接保持不变。
- **签名链接与令牌**：该令牌拥有服务器的全部管理权限，并[保存在数据库中](../operations/security.md#密钥与文件)。`.strm` 文件里只有签名，但能读到某个文件的人就能下载对应的录像。在服务器上重置令牌会让已有的签名全部失效：请用新令牌重新连接，再重新运行该步骤以替换 `.strm` 文件。
- **缩略图与弹幕**：开启 `copy_companions` 后，步骤收到的图片、弹幕（`.xml`）和字幕（`.ass`）文件会以原文件名复制到 `destination`，同名文件会被替换；空文件不会复制。
- **输出**：步骤收到的所有文件都会原样传给下一个步骤。`.strm` 文件和复制出来的文件不属于输出，后续的上传或删除步骤不会动它们。
- **在工作流中的位置**：把它放在 `copy` 模式的上传之后，例如 `rclone → strm → delete`，这样只有上传成功的文件才会生成链接。`move` 模式的上传，以及开启了 **上传后删除本地文件** 的上传，不会向后传递已被移除的文件，这时只能把它放在上传之前，链接会在上传完成前就已生成。该步骤只使用文件名，不会读取媒体文件本身。
- **同名文件**：视频和音频文件除扩展名外同名时，只为视频生成 `.strm` 文件，任务会把音频文件列为已跳过。**提取音频** 默认会在文件名后加上 `_audio`，因此它生成的文件有各自的 `.strm` 文件。多个视频同名时（例如 `part.flv` 和 `part.mp4`），`.strm` 文件会保留扩展名（`part.flv.strm` 和 `part.mp4.strm`），媒体服务器因此无法再把名为 `part` 的缩略图或弹幕文件与它们对应起来。如果两个输入来自不同目录但文件名完全相同，步骤会失败，且不会写入任何文件。
