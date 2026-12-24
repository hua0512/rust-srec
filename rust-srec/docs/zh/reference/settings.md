# 设置参考

在 **设置 → 全局** 中设置默认值。平台、模板和主播覆盖的关系见[配置层级](../concepts/configuration.md)。

## 全局设置 {#全局设置}

通过 **设置 → 全局** 访问。下表中的设置名即全局配置 API（`/api/config/global`）和配置备份中使用的字段名。设置项分为以下几类：

### 文件配置 {#文件配置-file-configuration}
| 设置 | 说明 | 默认值 |
|------|------|--------|
| `record_danmu` | 启用弹幕录制 | `false` |
| `danmu_statistics` | 每个会话的弹幕统计方式（见下文） | 默认值 |
| `auto_thumbnail` | 自动生成视频封面 | `true` |
| `output_folder` | 录制保存的基础目录（支持模板） | [按部署方式设置](../getting-started/configuration.md#选择录制目录)；已有数据库保留保存值 |
| `output_filename_template` | 录制文件的文件名模板 | 见[文件名模板](./filenames.md) |
| `output_file_format` | 默认输出封装格式（如 `mp4`、`flv` 等） | `flv` |

### 弹幕统计 {#弹幕统计}

开启 `record_danmu` 后，每个录制会话都会生成弹幕统计摘要，包含总数、活跃度时间线、高能时刻、最活跃的发言人、归一化高频短语，以及平台上报礼物时的礼物排行。`danmu_statistics` 用于调整该摘要，可在全局设置，也可按平台、模板和主播覆盖。未填写的字段保持默认值，因此 `{"top_talkers": 200}` 就是一份完整的覆盖配置。

| 字段 | 说明 | 默认值 |
|------|------|--------|
| `enabled` | 是否计算摘要。关闭后仍会录制弹幕文件，只是不再计算和保存包含观众昵称的摘要。 | `true` |
| `max_highlights` | 每个会话列出的弹幕与礼物高能时刻数量（0–50）。设为 `0` 可在保留其余弹幕统计的同时关闭高能时刻检测。 | `12` |
| `top_talkers` | 每个会话列出的发言人和礼物赠送者数量（1–500） | `100` |
| `top_phrases` | 每个会话列出的归一化高频短语数量（0–500）。设为 `0` 可在保留其余弹幕统计的同时关闭高频短语统计。 | `30` |
| `top_gifts` | 每个会话列出的礼物名称数量（1–500） | `20` |
| `rate_bucket_secs` | 活跃度时间线的时间粒度（秒，1–3600）。超长直播会自动放宽时间间隔，因此会话页面会读取实际使用的间隔，而不会直接套用配置值。 | `10` |
| `talker_capacity` | 跟踪的不同发言人数上限（64–8192）。低于此上限时计数精确；超出后转为近似估算，会话页面会用 `≈` 标注。 | `2048` |
| `phrase_capacity` | 跟踪的不同高频短语数量上限（64–8192），精确计数与近似估算规则同上 | `2048` |
| `gift_capacity` | 跟踪的不同礼物名称数量上限（16–8192） | `256` |

超出范围的值会被自动限制在有效范围内，而不会报错；同时，排行展示的数量不会超过实际跟踪的上限。

### 资源限制 {#资源限制-resource-limits}
| 设置 | 说明 | 默认值 |
|------|------|--------|
| `min_segment_size_bytes` | 保留分段的最小大小，更小的分段会连同弹幕文件一起删除。因直播分辨率或编码变化而结束的分段即使更小也会保留 | `1048576`（1 MiB） |
| `max_download_duration_secs` | 分段的最大时长（秒） | `0`（不限制） |
| `max_part_size_bytes` | 分段的最大大小 | `8589934592`（8 GiB） |

### 并发与性能 {#并发与性能-concurrency-performance}
| 设置 | 说明 | 默认值 |
|------|------|--------|
| `max_concurrent_downloads` | 最大同时录制任务数 | `6` |
| `max_concurrent_uploads` | 最大同时上传任务数，rclone、rship、百度网盘、阿里云盘与 CloudDrive2 上传合计 | `3` |
| `max_concurrent_cpu_jobs` | 最大并发 CPU 密集型任务数 | `0`（自动） |
| `max_concurrent_io_jobs` | 最大并发 I/O 密集型任务数（如移动、复制），不含上传 | `8`（`0` 表示自动） |
| `default_download_engine` | 录制使用的[引擎配置](../concepts/engines.md) ID，或用 `mesio`、`ffmpeg`、`streamlink` 选择内置引擎；也可以传入引擎名称，保存时会换成其 ID | `default-mesio`（内置的 Mesio 配置） |
| `default_extractor` | 默认用于解析流地址的提取器（`auto` 或 `streamlink`），可在平台、模板或主播层级覆盖 | `auto`（未设置或 `null` 时） |
| `queue_freshness_threshold_ms` | 排队等待刷新阈值（毫秒）。当某项录制在并发队列中等待时间超过该阈值时，rust-srec 会在开录前重新检查主播，以刷新流地址和请求头；对签名 URL 会在几分钟内过期的平台尤其有用。设为 `0` 表示每次排队等待都会刷新。 | `60000`（60 秒） |
| `pipeline_cpu_job_timeout_secs` | 单个 CPU 密集型处理管道任务的最长运行时间，超时即取消（最小 `1`） | `3600` |
| `pipeline_io_job_timeout_secs` | 单个 I/O 密集型处理管道任务（包括上传）的最长运行时间，超时即取消（最小 `1`） | `3600` |
| `pipeline_execute_timeout_secs` | `execute` 处理器命令的最长运行时间，工作流步骤设置了 `timeout_secs` 时以后者为准（最小 `1`） | `3600` |
| `gpu_health_probe_interval_secs` | GPU 健康监视器调用 `nvidia-smi` 探测的间隔秒数；修改在下一次探测时生效（最小 `1`） | `30` |

`default_extractor` 与 `default_download_engine` 相互独立，也可在平台、模板或主播层级覆盖。参见[引擎与提取器选择](./configuration-overrides.md#引擎与提取器选择)。

### 网络与系统 {#网络与系统-network-system}
| 设置 | 说明 | 默认值 |
|------|------|--------|
| `streamer_check_delay_ms` | 检查主播状态的间隔（毫秒），也可在平台、模板或主播设置的 **网络 → 监控** 中覆盖 | `60000`（60 秒） |
| `offline_check_delay_ms` | 离线检查的间隔（毫秒） | `10000`（10 秒） |
| `offline_check_count` | 确认主播离线所需的连续离线信号次数。正常结束的录制计为第一次，因此按默认值会话会在第二次离线检查时结束，详见[离线判定](./configuration-overrides.md#离线判定和下载失败恢复共用同一个次数)。同一个生效配置值也决定连续下载失败多少次后进入临时冷却；下载失败阈值最低为 `2`。 | `3` |
| `proxy_route` | **默认代理**：平台、模板、主播或账号未自行设置时的连接方式。可选 **直连**、**系统代理** 或[已保存的代理](#代理-proxies)。详见[代理](../concepts/configuration.md#proxies)。 | **直连**；首次启动或升级时设置了代理环境变量则为 **系统代理** |
| `stream_proxy_allow_private_targets` | 允许播放器的 **服务器代理**、代理测试、直接下载以及直接流 URL 解析访问私有或本地网络上的地址 | `false` |
| `public_url` | **公网 Web 地址**：访问当前 rust-srec Web 界面的基础地址（例如 `https://srec.example.com`），供 Telegram **直达按钮**、Discord 嵌入卡片、Gotify 点击跳转与邮件通知直达会话、任务与设置页。留空时回退到 `RUST_SREC_PUBLIC_URL`。 | `null` |
| `log_filter_directive` | 持久化的后端日志过滤指令（启动时应用，并可通过日志设置或日志 API 实时更新） | `rust_srec=info,sqlx=warn,mesio_engine=info,flv=info,hls=info` |

### 代理 {#代理-proxies}

**设置 → 代理** 列出供全局、平台、模板、主播、账号、通知渠道和上传步骤使用的已保存代理。此处的更改会立即保存。

| 字段 | 说明 |
|------|------|
| 名称 | 选择代理时显示的名称；不能重复（不区分大小写） |
| 地址 | `http`、`https`、`socks5` 或 `socks5h` 地址，写成 `scheme://host[:port]`（端口可选），不含路径和登录信息 |
| 用户名、密码 | 可选的登录信息。用户名会显示，密码从不显示；编辑时留空即保留原密码。 |

每一行显示有多少设置在使用该代理，展开后可查看具体引用方。**测试** 用于检查通过该代理能否访问某个平台的首页或其他地址。正在使用的代理不能删除。页面顶部会显示从服务器[环境变量](./environment.md#网络)中检测到的系统代理。各项选择如何组合，详见[代理](../concepts/configuration.md#proxies)。

### 保留策略 {#保留策略-retention}

| 设置 | 说明 | 默认值 |
|------|------|--------|
| `job_history_retention_days` | 已结束处理管道、任务及上传历史的保留天数；`0` 表示永久保留 | `30` |
| `notification_event_log_retention_days` | 通知事件的保留天数；`0` 表示永久保留 | `30` |
| `output_retention_days` | 已结束会话输出的保留天数；`0` 表示禁用自动清理 | `0` |
| `output_retention_delete_files` | `false`：仅删除输出记录；`true`：同时删除受跟踪的本地文件 | `false` |

在 **全局设置 → 保留策略** 中配置输出保留。清理在启动时及每 30 分钟运行一次，跳过正在运行、最近更新或等待计划重试的处理任务；处理器占用文件时会推迟清理。文件删除还会跳过正在录制的目录以及最近修改或共享的文件，删除失败时保留记录以便后续重试。

选择 **仅删除记录** 会保留磁盘上的实际文件。记录移除后，这些文件便不再受系统跟踪，即使之后改为 **删除记录和文件**，也无法再自动清理它们。此策略仅涵盖已登记的媒体输出，不包括其他任意文件、所有后处理派生文件、远程存储副本或会话分段历史。

### 后处理 {#流水线配置-pipeline-configuration}
Rust-Srec 会在三个阶段运行后处理步骤（如转换格式、上传、自定义脚本），在 **处理管道** 标签页中设置：
- **录制中 · 每个分段**（`pipeline`，标签页 **每个分段**）：分段中的每个视频或弹幕文件完成后运行。
- **分段弹幕就绪时**（`paired_segment_pipeline`，标签页 **分段 + 弹幕**）：同一分段的视频和弹幕文件都就绪后运行。
- **直播结束时**（`session_complete_pipeline`，标签页 **直播结束**）：整个直播会话结束后运行一次。

参见[什么任务放在哪个阶段](../concepts/pipeline.md#什么任务放在哪个阶段)。

<Callout type="info" title="目录组织">

将 `output_folder` 设置为 `{streamer}/%Y-%m-%d` 可按主播分类并按日期建立子文件夹。`output_filename_template` 则可使用 `%H-%M-%S_{title}` 作为文件名。

</Callout>
