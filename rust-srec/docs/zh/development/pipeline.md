# 管道执行约定

面向实现处理器、持久化和恢复逻辑的贡献者。用户需要了解的文件传递及失败行为见[工作流指南](../concepts/pipeline.md)。

## 处理器结果约定 {#处理器结果约定}

媒体处理器共用输出规划、顺序执行以及单文件跳过结果的构造逻辑。音频提取、元数据、缩略图和 remux 的单输入任务使用第一个输出覆盖路径；批量任务则要求每个输入对应一个输出覆盖路径，或完全省略输出覆盖。ASS 与 DanmakuFactory 则严格按选中的视频/XML 输入逐一映射输出。具体命名规则及空字符串的含义仍由各处理器自行决定。

音频提取、元数据、缩略图和 remux 通过公共执行驱动采用暂存后统一发布机制：任务的每个输出都会先写入临时文件，待整批处理完成后再一起发布，因此批量处理中途失败或被取消时不会发布任何文件，某一项的输出也不可能覆盖另一项的输入。ASS 保留自身的产物匹配循环，但复用相同的暂存发布机制。源文件仍在发布成功后才删除，被跳过的源文件会被保留。输出列表、成功/跳过输入及日志均保持输入顺序，现有元数据格式不变；批量任务会汇报已处理项目的输入与输出字节大小总和。

当处理器报告部分输入失败时，即使其余输入已处理完成，整个任务（及其所在的工作流步骤）也会标记为失败，并在错误信息中列出每个失败的输入。已经发布的文件会保留在磁盘和任务的产物历史中，重试时会跳过它们继续处理。rclone 移动、rship 传输或百度网盘上传中途失败时，会按文件分别记录各自的结果，而不是把全部文件一概记为失败。复制和移动步骤会拒绝两个会落到同一目标文件名的输入；若录制时长短于所请求的时间点，缩略图步骤会改取第一帧。

路径处理机制共用文件系统解析逻辑，同时保留各自策略：ASS 命令中的路径保持词法形式；remux 会解析已存在的相对命令路径，并在 Windows 和 macOS 上采用尽力解析与不区分大小写比较。暂存输出校验会检查操作系统原生文件身份（包括硬链接），通过父目录解析尚不存在的目标输出路径，并向上传播 I/O 错误。传输类处理器仍在源文件可能被消耗前记录其大小，且仅在确认源文件已不存在时才视其为先前已完成的传输。

## 处理器契约与阶段检查 {#processor-contracts}

每个处理器都通过 `Processor::contract()` 声明静态契约；该 trait 方法没有默认实现，新处理器若未声明将无法编译。契约会列出处理器接受的文件类型（`video`、`audio`、弹幕 XML 对应的 `chat`、ASS 对应的 `subtitle`、`image`、`archive`、`other`；为空表示接受任意类型）、它是仅需单个文件还是需要视频及其配对弹幕（`video_with_chat`）、输出产物类型（`same_kind`、类型列表、`passthrough`、`nothing` 或 `unknown`）、被跳过的输入是否继续向下游传递、调用的外部工具，以及是否参与静态检查（`execute` 声明 `checked: false`）。文件类型通过与处理器共用的扩展名判断函数分类。契约本身保持静态；`Processor::file_flow(config)` 返回套用步骤配置（`operation=move`、`remove_source_after_upload`、`passthrough_inputs` 等）后的结果：步骤产生什么、是否透传输入、扣留哪种文件，以及是否删除输入。`Processor::accepted_kinds(config)` 返回套用配置后接受的文件类型，目前只有 `execute` 会用 `input_kinds` 缩小范围。下文的检查、[模拟](#simulation)和调度器都读取这些结果，因此处理器只需在一处描述自己如何处理文件。`tests/fixtures/step_file_flow.json` 为每个处理器及其模式各提供一个用例。`Processor::config_problem(config)` 报告任务无法使用的设置。`GET /api/pipeline/processors` 会返回各处理器契约、适用的阶段（`segment`、`paired`、`session`）、在 `segment` 阶段下会跳过的文件类型，以及 `writes_files`：后续步骤收到的是它生成或复制的文件，而不是它自己收到的文件。

阶段适配结果均按需计算，从不持久化。`video_with_chat` 处理器不适合每次只送入单个文件的 `segment` 阶段；其余契约适合所有阶段。工作流的兼容阶段为其所有已解析且参与检查的步骤兼容阶段的交集，并在工作流响应中通过 `compatible_stages` 字段返回。

`POST /api/pipeline/validate` 接受可选的 `stage` 参数；未提供时仅运行与阶段无关的规则。可选的 `feeds_later_stage` 表示后续阶段是否有步骤要使用本阶段的文件：为 `false` 时跳过与文件传递有关的规则，未提供时这些规则以 `info` 而非 `warning` 报告。响应新增 `issues` 数组，每项包含 `code`、`severity`（`warning` 或 `info`）、可选的 `step_id`、`params` 以及英文 `message`；每条警告的 `message` 也会同步追加到 `warnings` 中以兼容旧客户端。错误仍以字符串形式返回并会阻止保存；所有 `issues` 代码都不会阻止保存或运行。不参与检查的步骤及其所有下游步骤免受 `input_kind_unavailable`、`upload_receives_derivative_only` 和 `receives_nothing` 规则约束。

| 代码 | 级别 | 触发条件 |
| --- | --- | --- |
| `stage_mismatch` | warning | 步骤不适合请求的阶段；`params.suggested_stage` 给出适合的阶段 |
| `input_kind_unavailable` | warning | 步骤接受的任何类型都无法到达它。根步骤收到阶段的到达类型（`segment`：视频或弹幕；`paired`：视频和弹幕；`session` 或未指定阶段：全部）；其他步骤收到上游的实际产物，若上游会传递跳过的输入，还包括上游的输入。弹幕到达 `ass_burnin` 也算满足，因为它会通过会话配对找到 ASS 文件 |
| `upload_receives_derivative_only` | warning | `rclone`、`rship`、`baidupcs`、`aliyunpan` 或 `clouddrive2` 步骤只收到图片、字幕或归档文件，而该阶段的根输入包含视频 |
| `receives_nothing` | warning | 步骤的所有上游都不产生任何文件，例如 `rclone` 移动或 `delete` 之后的步骤 |
| `skips_other_kind` | info | 在 `segment` 阶段下，根步骤只接受部分类型并跳过其余类型 |
| `tool_not_found` | warning | 按处理器自身的查找方式（配置路径、路径变量、`PATH`）找不到所需工具；结果会短暂缓存 |
| `deletes_while_read` | warning | 某步骤会删除或移走文件，而另一个不一定先于它完成的步骤仍要读取这些文件：可能是同级步骤（由选项在成功后删除输入时），也可能是经由其他步骤原样传递而收到相同文件的步骤。`params.upstream` 列出读取文件的步骤 |
| `needed_file_not_awaited` | warning | 步骤处理每个文件时还需要另一个文件，例如 `ass_burnin` 需要字幕，而生成它的步骤不一定先于该步骤完成 |
| `link_date_mismatch` | warning | `strm` 步骤的 `content` 含时间占位符，且至少一个上传步骤的目标路径也含时间占位符，但没有任何一个这样的上传步骤与 `strm` 步骤同时使用 `time_anchor: session_start` |
| `settings_invalid` | warning | 无法读取步骤配置，任务会失败；原因见 `params.detail` |
| `settings_ignored` | warning | 无法读取步骤配置，任务会按默认值运行；原因见 `params.detail` |
| `setting_missing` | warning | 步骤缺少必需的设置，例如上传的目标位置；设置名见 `params.setting` |
| `output_name_clash` | warning | 两个步骤读取相同的文件且输出同名，例如两个 `filename_suffix` 相同的 `thumbnail` 步骤，或两个 `format` 相同的 `remux` 步骤 |
| `removes_after_failed_copy` | warning | 上传或复制步骤设置了 `continue_on_failure`，而它失败时，后续删除或移动文件的步骤仍会收到这些文件 |
| `video_not_handed_on` | warning 或 info | 在 `segment` 或 `paired` 阶段下，某个步骤的视频没有到达任何输出步骤，而该阶段传出了其他文件。`paired` 阶段只检查在该阶段生成的视频，因为 `session` 阶段本来就有录制文件 |
| `recording_not_handed_on` | warning 或 info | 在 `segment` 阶段下，没有步骤传出视频，该阶段只传出了由录制文件生成的文件 |
| `handed_on_file_removed` | warning 或 info | 步骤设置了 `pass_to_next_stage`，但后续步骤会删除它传出的文件 |

`GET /api/pipeline/lint-report` 会对每个已保存的阶段配置（全局、平台、模板、主播）按对应阶段运行同样的分析，并对每个工作流在不指定阶段的情况下进行分析，仅返回至少存在一条警告的条目。如果同一份配置中还有 `session` 步骤，则以 `feeds_later_stage: true` 分析；否则不提供该值，因为空的阶段可能继承自其他层级。该接口不执行外部工具查找，因此不会报告 `tool_not_found`（否则缺少某个工具时，所有用到它的内置工作流都会被列出）；此类警告仍由 validate 接口返回。工作流条目也不报告 `setting_missing`，因为内置工作流可能本来就需要用户填写目标位置。若某条目的分析因仓储错误失败，会记录日志并跳过该条目。报告在请求时实时计算，不做存储。

## 模拟 {#simulation}

`POST /api/pipeline/preview` 针对一场直播运行一份配置，不创建任务，也不触碰文件。它是唯一的模拟器：Web 界面把未保存的步骤发给它并绘制结果，自身不包含任何文件规则。模拟器（`srec-pipeline` 中的 `manager/preview/simulator.rs`）不按名称识别任何处理器，只依据 `Processor::file_flow`、`written_file`、`destination` 和 `skip_reason` 工作，并在扇入、阶段间传递和失败处理上遵循与调度器相同的规则。

| 字段 | 含义 |
| --- | --- |
| `streamer_id` | 使用哪个主播的录制和已保存设置。除非同时提供 `sample` 和 `draft`，否则必填 |
| `session_id` | 该主播的某场历史会话，默认为最近一场。提供 `sample` 时忽略 |
| `sample` | 用虚构的直播代替会话：`parts` 为分段数，`chat` 表示每个分段是否有弹幕文件 |
| `draft` | 各阶段未保存的步骤（`segment_pipeline`、`paired_pipeline`、`session_pipeline`）以及 `record_danmu`。未提供时使用该主播已保存的生效配置 |
| `fail` | 假定每次运行都会失败的步骤，由 `stage` 和 `step_id` 指定 |

响应在 `files` 中统一列出文件，各阶段和步骤按位置引用它们；每个引用列表都带有 `total`，并且最多包含前 50 个文件。嵌套工作流中的步骤有自己的 ID，`submitted_id` 指出它来自提交的哪个步骤。`outputs_unknown` 标记无法事先得知输出文件的步骤，例如 `execute`。会失败的步骤带有 `failure`，其中 `file` 是相关文件，`reason` 为以下之一：`assumed`（由 `fail` 指定）、`no_matching_subtitle`、`same_name`（它的两个文件会同名）、`replaces_input`，或 `already_there`（设置为不覆盖）。`stopped` 标记因此无法运行的步骤。

e2e 测试 `workflows_leave_the_files_that_their_simulation_keeps` 会在录制的直播上真正运行工作流，并将磁盘上的文件与模拟结果对比。如果处理器以新的方式命名或删除文件，请扩展该测试。

配方响应中的 `outcome` 由同一个模拟器针对一场简短的示例直播计算得出。设置向导在浏览器中组合工作流，因此它的测试会把各种选择对应的方案写入 `tests/fixtures/setup_wizard_plans.json`，再由 e2e 测试逐一模拟。

## 跳过原因与步骤结果 {#skip-reasons}

处理器会将每个未处理的输入上报为 `SkippedInput`，包含 `SkipReason`、可选的 `detail`（与日志一样经过敏感信息脱敏处理）以及该文件是否继续向下游传递。跳过整个任务的处理器（例如未收到视频的 `ass_burnin` 或未收到 XML 的 `danmaku_factory`）会为每个输入各记录一条。旧版 `{"status":"skipped","reason":…}` 任务元数据保留原有键名。

| 代码 | 含义 |
| --- | --- |
| `wrong_kind` | 输入类型不被该处理器接受；`detail` 为收到的类型 |
| `unsupported_format` | 处理器接受这类文件，但不支持其格式，例如为 `.ts` 写入元数据；`detail` 为扩展名 |
| `already_image` | 输入已经是图片 |
| `no_video_frames` | 输入没有可截取画面的视频流 |
| `no_audio_stream` | 输入没有音频流 |
| `no_matching_subtitle` | 没有与视频匹配的字幕 |
| `subtitle_missing` | 匹配到的字幕文件不存在 |
| `subtitle_already_used` | 该字幕已在本任务中内嵌到同一录制的另一个副本 |
| `no_output_produced` | 工具没有产生输出，例如 DanmakuFactory 处理空弹幕文件 |
| `excluded_by_filter` | 输入匹配了排除规则 |
| `unchanged_on_remote` | 远程存储中已有相同文件 |
| `file_not_found` | 要删除的文件已不存在 |
| `no_inputs` | 依赖步骤没有产生任何文件，DAG 步骤未创建任务就直接完成 |

被跳过的输入保存在任务的执行信息中（JSON 格式，无需数据库迁移）。任务的 `outcome` 在读取时动态推导：已完成任务跳过了全部输入时为 `nothing_to_do`，跳过部分输入时为 `partially_skipped`，其余情况（包括引入跳过原因之前记录的历史任务）为 `processed`。任务状态仍保持 `COMPLETED`，因此状态的 CHECK 约束、触发器和部分索引均不受影响。步骤完成时会把结果写入 `dag_step_execution.outcome`，以便列表和汇总查询直接统计；未创建任务即完成的步骤记为 `nothing_to_do`，原因为 `no_inputs`。DAG 列表与状态响应新增 `steps_nothing_to_do` 字段，当所有步骤均无需处理时 `outcome` 为 `nothing_to_do`。WebSocket 消息和通知事件均不携带该结果字段。

## 重启时恢复弹幕分段 {#重启时恢复弹幕分段}

恢复流程通过路径精确关联已存储的 XML 输出与视频分段：把视频路径的扩展名替换为 `.xml` 后，必须与已存储的 XML 路径完全匹配；不会根据标题中的数字或媒体输出 ID 推断分段序号。若找不到匹配分段，或多个不同分段序号映射到同一个 XML 路径，该 XML 输出会被跳过并记录警告。恢复数据库时应保持原始视频与 XML 路径记录一致；无法匹配的历史文件不会被自动分配分段或重新执行配对处理。

## 错误处理 {#错误处理}

配对分段管道和会话完成管道会先接收视频输入，再接收弹幕输入。会话完成管道的输入按分段序号排序，配对管道的输入保留收集顺序。视频与弹幕文件的对应关系按分段记录为管道的会话配对信息并随管道持久化，每个步骤均可读取，重启或重试后依然可用。字幕转换和烧录严格在同一分段内配对：若某分段没有弹幕文件，该分段视频不会添加字幕，也不会错位影响后续分段的配对。每份字幕在单次任务中只烧录一次；同一任务中若出现同一录制文件的第二个副本，会原样透传并记录说明。录制文件旁不再写入辅助文件；旧版本遗留的 `_inputs.json` 文件已不再使用，可直接删除。

DAG 完成后，会把输出步骤的输出传给下一阶段。输出步骤包括叶子步骤，以及所有设置了 `pass_to_next_stage` 的步骤。如果某个文件已不存在，且只由非叶子步骤传出，就会被忽略，因为后续步骤可能已将其删除；叶子步骤的输出即使缺失也会保留，让需要该文件的步骤报错。DAG 失败或被取消时，只要它开始时收到的文件都还在，就不传出任何文件，下一阶段直接使用那些文件；一旦其中有文件不存在，DAG 会改为传出输出步骤的输出，以及尚未被其他已完成步骤使用的已完成步骤输出，但仅限仍然存在的文件。

会话完成管道还会收到每个配对管道传出的文件，并在会话配对信息中按分段记录为 `paired`。其中的视频排在各分段自身的视频之后，其余文件排在弹幕输入之后。对于这类分段，已不存在的自身文件会被忽略；如果配对输出只是某个仍在原处的文件的副本，也会被忽略。配对管道未运行，或虽然失败但自身文件都还在的分段，只提供自身的文件，若其中有文件缺失，需要该文件的步骤会失败。如果所有分段都没有剩余文件，则不会创建会话完成管道。

会话配对信息还会用 `failed_segments` 列出分段管道或配对管道失败、被取消的分段。处理器在移除或移走输入文件之前必须调用 `ProcessorContext::keeps_source`，若返回 `true` 则必须把文件留在原处；共用的移除辅助函数已包含此检查。

正常完成与重启恢复均按 DAG 定义顺序收集这些输出，保留每个路径的首次出现，并在 Windows 和 macOS 上执行不区分大小写比较。若缺少步骤记录或输出数组格式无效，恢复流程会保留有效输出并报告未完整完成。重复完成同一步骤不会重复创建下游任务，也不会再次递增 DAG 的已完成步骤计数。

重试退避与任务进度上报遵循以下约定：

- **重试退避与 `retrying` 阶段**：`delete`、rclone、rship 和 BaiduPCS 的重试等待时间按指数增长，单次等待上限为 30 秒（极端配置值亦受此上限约束），重试次数仍按配置执行。每次 rclone、rship 或 BaiduPCS 上传重试前，任务日志会记录失败的尝试与等待时长，任务进度在下一次尝试开始前将 `phase` 上报为 `retrying`（不携带字节数、速度和 `eta_secs`）。自首次重试起，快照携带 `attempt` 和 `max_attempts`，表示本次任务运行内上传自身的尝试序号，与任务级重试次数相互独立。
- **FFmpeg 与 DanmakuFactory 进度**：FFmpeg 的两种上游时间戳字段对外统一换算为毫秒单位的 `out_time_ms`。`duration_ms` 为本次运行实际写出的时长（即 FFmpeg 报告的输入时长按转封装裁剪设置缩短后的值）；`percent` 和 `eta_secs` 据此计算，在 FFmpeg 报告结束前 `percent` 始终小于 100。多文件任务上报 `files_done` 和 `files_total`，FFmpeg 步骤不计入按文件类型直接透传的输入（如弹幕 XML）。多文件 FFmpeg 或 DanmakuFactory 任务的 `percent` 覆盖整个任务且每个文件均分份额，而 `out_time_ms` 与 `duration_ms` 仅描述当前正在处理的文件；`eta_secs` 也只覆盖该文件，因此 FFmpeg 任务仅在处理最后一个文件时上报 `eta_secs`。DanmakuFactory 不提供单文件内进度，因此只显示当前已处理到第几个文件。
- **复制、移动、压缩与 BaiduPCS 统计**：复制和移动任务按整个任务统计字节数与文件数，且均不计入被排除的输入：`bytes_done`、`bytes_total` 和 `percent` 覆盖全部待复制或移动的文件，速度取当前正在复制的文件速度，`eta_secs` 为整个任务剩余字节按该速度推算的耗时。压缩任务同样按整个任务统计字节数，速度为任务开始以来的平均速度，`eta_secs` 按该速度推算剩余耗时。BaiduPCS 上传也按整个任务统计字节数和文件数（计入同一次运行中先前尝试已上传完成的文件），最多每秒上报一次，速度为 BaiduPCS-Go 并发上传各文件的速度之和。
- **`phase` 状态与 `current_file`**：任务正常推进 `percent` 时不设置 `phase`。当 FFmpeg 写完最后一帧后重写 MP4（例如为快速启动把索引移至文件头）时，`phase` 为 `finalizing`，此时该文件对应的 `percent` 份额停在 99% 且不上报速度与 `eta_secs`，直至 FFmpeg 报告结束；rclone 或 rship 发送完所有字节后、等待目标存储确认传输中文件期间，`phase` 同样为 `finalizing`。当 BaiduPCS 上传中正在处理的文件均尚未产生进度时（BaiduPCS-Go 发送前需先检查网盘并计算文件哈希，期间无进度输出），`phase` 为 `preparing`，已有计数保持不变；rclone 或 rship 在传输中的文件尚未发送数据时（例如为支持随上传保存校验和的目标——如 S3 分片上传——预先计算哈希，或首次传输前列举目标目录并比对已有文件，其中校验和比对可能需要读取整个文件），`phase` 同样为 `preparing`。FFmpeg、复制、压缩、DanmakuFactory、rclone、rship 和 BaiduPCS 任务会在 `current_file` 中给出正在处理的文件名（不含目录路径）；rclone、rship 和 BaiduPCS 同时发送多个文件时不填写 `current_file`。`raw` 字段不包含文件路径。
- **内存快照生命周期**：任务进度仅保存在内存中。任务在首次上报进度前（包括重启后）没有快照，结束时快照随即丢弃；无快照时 `GET /api/pipeline/jobs/{id}/progress` 返回 404。

禁用覆盖时，暂存输出在 Windows、Linux 和 macOS 上均使用操作系统原生的不覆盖式发布机制，因此不支持硬链接的文件系统仍能安全发布文件，且不会覆盖并发竞争写入的目标文件；既不支持不覆盖式发布也不支持硬链接的平台会返回错误。处理器被丢弃（取消）后，临时文件会在异步工作线程之外尽力清理；正常发布则会等待提交或回滚完成。字幕和字体路径中的单引号与滤镜图分隔符由后端自动处理，无需用户额外转义。

- **快速失败（Fail-fast）**：某个步骤失败时，只取消直接或间接依赖它的步骤。独立分支上的步骤继续运行并正常完成；工作流保持进行中并把该失败记录为错误，直到没有步骤在运行时才标记为失败。重试只会重新运行失败和被取消的步骤。
- **失败后继续**：设置了 `continue_on_failure` 的步骤最终失败时，其记录变为 `FAILED` 并写入 `outputs`，依赖它的步骤将其视为已完成。如果 `FileFlow::hands_on_inputs_after_failure` 成立，`outputs` 为该任务的输入，否则为空数组。`outputs` 为空值（NULL）的 `FAILED` 记录表示该失败中止了工作流。重试不会改动前一种记录。
- **重试**：可以手动或自动重试失败步骤。重试会先检查每个要重新启动的任务，再修改任何数据；若重启中途出错，工作流会带着重试错误再次失败，并保持可重试。被取消但从未创建任务的步骤所在的工作流同样可以重试。启动时，若某个运行中步骤所对应的任务早已失败或被取消，其工作流会被标记为失败，以便重试。
- **日志**：每个步骤都会保存执行日志，便于排查问题。

重试和重启恢复会保留任务已有的步骤耗时、日志计数、文件大小信息及产物历史，开始新的尝试不会重复写入先前的日志。处理器运行前会先持久化当前处理器信息；如果写入失败或已存储的执行信息无效，任务会停止处理并报错，不会覆盖原始元数据。完成和失败状态更新也会保留执行信息中已存储的其他字段。

产物历史可能包含先前尝试已经发布的文件，后续失败不会删除这些文件。处理器负责管理各自暂存的临时输出，清理限制见上文。
