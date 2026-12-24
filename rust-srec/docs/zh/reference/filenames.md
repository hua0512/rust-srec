# 文件名模板变量 {#文件名模板变量}

Rust-Srec 支持在 `output_folder` 和 `output_filename_template` 中使用两类占位符。

## 大括号变量 {#大括号变量-curly-brace-variables}
这些变量将被替换为主播或会话相关的元数据。

| 变量 | 说明 |
|------|------|
| `{streamer}` | 主播显示名称，文件名中不允许的字符会替换为 `_` |
| `{title}` | 当前直播标题，同样经过字符替换（在录制模板中限制为最多 150 字节；后处理目标路径模板不截断） |
| `{platform}` | 平台名称（如 `bilibili`） |
| `{session_id}` | 录播的唯一 ID（仅适用于 `output_folder`） |

## 百分号占位符（FFmpeg 风格） {#百分号占位符-percent-placeholders-ffmpeg-风格}
这些占位符将被替换为日期、时间或序列信息。

| 占位符 | 说明 |
|--------|------|
| `%Y` | 年份（YYYY） |
| `%m` | 月份（01–12） |
| `%d` | 日期（01–31） |
| `%H` | 小时（00–23） |
| `%M` | 分钟（00–59） |
| `%S` | 秒数（00–59） |
| `%i` | 3 位补零的分段序列号（`001`，默认从 `1` 开始）；仅适用于 `output_filename_template` |
| `%t` | Unix 时间戳 |
| `%%` | 字面量百分号 |

时间占位符按服务器本地时区渲染。无法识别的 `%` 序列保持原样。

`output_filename_template` 命名的是文件而不是路径，目录层级请放在 `output_folder` 中。`/`、`:` 等文件名中不允许的字符可能会被替换为 `_`。展开后，录制文件名（不含扩展名）若超过 200 字节，会按 UTF-8 字符边界截断并在末尾附加 `...`，以满足文件系统限制。

示例：将 `output_folder` 设为 `/rec/{streamer}/%Y-%m-%d`，`output_filename_template` 设为 `%H-%M-%S_{title}`。

## 流水线目标路径占位符 {#流水线目标路径占位符}

后处理目标路径字段（例如 rclone、rship 和百度网盘的 `destination_root`，以及 **复制或移动** 操作的 `destination`）支持 `{platform}`、`{streamer}`、`{title}`、`{streamer_id}`、`{session_id}`，以及上述相同的 `%Y`、`%m`、`%d`、`%H`、`%M`、`%S`、`%t`、`%%` 时间占位符。时间占位符按服务器本地时区渲染。

上传处理器（rclone、rship 和百度网盘）默认按任务创建时间展开时间占位符。将 `time_anchor` 设为 `session_start` 后，同一场直播的所有分段都会归入开播日期对应的目录，即使直播跨过午夜也不会拆到次日目录。**复制或移动** 在省略 `time_anchor` 时默认按实际执行时间展开；如需固定参考时间点，可将其设为 `job_created` 或 `session_start`。

使用会话开始时间作为参考点时，请在文件名模板中保留 `%Y%m%d-%H%M%S` 或 `%t`。如果多个会话向同一个目标目录写入同名文件，rclone、rship 以及本地 **复制或移动** 操作可能会因具体操作和参数而覆盖或跳过文件。

**生成 STRM**（`strm`）的 `destination` 和 `content` 按同样的规则展开，但默认使用开播时间，将 `time_anchor` 设为 `job_created` 后改用任务创建时间。`content` 链接还支持当前文件的 `{filename}`、`{stem}` 和 `{ext}`，详见[操作参考](./processors.md#strm)。
