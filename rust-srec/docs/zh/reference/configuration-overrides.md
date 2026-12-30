# 覆盖配置参考

供 API 客户端和高级配置使用。继承示例见[配置层级](../concepts/configuration.md)。

## 各项设置分别在哪一层配置 {#各项设置分别在哪一层配置}

并非每个字段在每一层都可以设置。下面的列表对应解析器和构建器实际读取的内容。

- 仅全局层（基础默认值 + 运行时参数）：`auto_thumbnail`、并发/任务上限、日志过滤指令
- 仅平台层：`platform_specific_config`
- 仅模板层：`platform_overrides`、`engines_override`
- 仅主播层：`streamer_specific_config`（JSON 对象，见下文）

<Callout type="tip" title="各层的字段名并不相同">

平台层和模板层存储的字段名为 `stream_selection_config`（JSON），合并后会写入 `MergedConfig.stream_selection`；主播覆盖同样使用 `stream_selection_config` 这个键。全局层的引擎和提取器默认值字段名为 `default_download_engine` 和 `default_extractor`，而平台、模板和主播层使用 `download_engine` 和 `extractor`。

</Callout>

## 合并规则（重要细节） {#合并规则-重要细节}

构建器的策略刻意保守：绝大多数字段都是“有值则覆盖”。

### 标量：高优先级层覆盖 {#标量-高优先级层覆盖}

对于大部分字符串/数字/布尔字段，只要高优先级层提供了值，就会替换低优先级层的值。

### 监控间隔 {#monitoring-intervals}

`streamer_check_delay_ms` 控制未开播主播的例行检查间隔，支持全局、平台、模板和主播四层覆盖：高优先级层留空（`null`）时沿用下层配置，批量检测结果的缓存复用时长会跟随该主播实际解析出的检查间隔。Bigo 开启且正常工作于开播通知时，例行离线检测会在可配置的批量安全复核间隔（`notification_safety_check_secs`，默认 10 分钟）之间跳过请求；通知失效后自动回退到此间隔执行批量轮询，单独关闭 **批量检测** 的主播同样按此间隔检查。平台、模板和主播层覆盖值最低为 `1000` 毫秒（1 秒），全局层低于 `100` 毫秒的值会修正至 `100` 毫秒，各层的检查间隔上限均为 `2592000000` 毫秒（30 天）。

### 离线判定和下载失败恢复共用同一个次数 {#离线判定和下载失败恢复共用同一个次数}

`offline_check_count` 是连续离线信号的统一容忍次数。运行时会根据全局、平台、模板和主播配置合并出每个主播的生效值，并将其同时用于：

- 确认主播离线并结束录播前所需的连续离线信号次数
- 连续下载失败后让主播进入临时冷却的失败次数

因直播停止而正常结束的录制计为第一次离线信号，其余信号来自间隔为 `offline_check_delay_ms` 的离线检查。按默认值（`3` 次、10 秒），会话会在第二次离线检查时结束，即录制停止后约 20 秒；次数设为 `1` 或 `2` 时，会话在第一次检查时即结束。因网络或下载错误中断的录制不计入离线信号，仍需完成全部 `offline_check_count` 次检查。若主播在确认离线前重新开播，录制会在同一个会话中继续。如果直播流本身已标明结束（例如 HLS 播放列表的结束标记或 DASH 节目结束），会话会立即结束。

默认值为 `3`。即使将 `offline_check_count` 设为 `1`，下载失败阈值也至少为 `2`，以避免单次临时 CDN 或网络波动立即触发冷却。达到阈值后，冷却时长从 60 秒起算，后续连续失败每次翻倍，最长为一小时。只要状态检查成功或下载持续取得进展，累计失败状态就会清零。

`offline_check_delay_ms` 控制离线确认检查的间隔以及相关的会话防抖缓冲窗口，但不影响下载失败后的冷却时长。

这两个配置最终都不会低于各自的下限：`offline_check_count` 至少为 `1`，`offline_check_delay_ms` 至少为 `1000`。平台、模板和主播层都会执行下限限制，构建合并配置时会再次检查，因此即使全局层填了低于下限的值，也会在被读取前自动修正至下限。

<Callout type="warning" title="已弃用的兼容格式">

序列化 `StreamerMetadata` 中的别名 `effective_offline_check_count` 和 `effective_offline_check_delay_ms` 已弃用，将在未来版本中移除。新的集成必须使用 `offline_check_count` 和 `offline_check_delay_ms`。

</Callout>

### Cookies 不是配置字段 {#cookies-有值即覆盖-空字符串同样算有值}

Cookies 属于凭据配置，而不属于平台、模板或主播配置。某个作用域使用哪个账号，由其[凭据选择](#凭据选择-json)决定。

平台和模板配置中旧的 `cookies` 字段已不再读取。如果请求仍设置了该字段，服务端会拒绝并返回 HTTP 422（`COOKIES_REPLACED`），避免客户端在不知情的情况下丢失账号；值为 `null` 或空字符串时则会被接受并忽略。请改为通过 `/api/credentials` 将账号添加为凭据配置，再在对应作用域中选择它。

### 流选择：由 `StreamSelectionConfig::merge` 合并 {#流选择-由-streamselectionconfig-merge-合并}

流选择的合并有特殊语义：

- `preferred_formats`：仅当提供非空数组时覆盖
- `preferred_media_formats`、`preferred_qualities`、`preferred_cdns`：仅当非空时覆盖
- `min_bitrate`、`max_bitrate`：仅当非零时覆盖
- `blacklisted_cdns`：与低优先级层取并集而非替换，因此高优先级层只能追加排除项

`preferred_cdns` 和 `blacklisted_cdns` 中的条目只要与平台给出的 CDN 名称部分相符即算匹配；平台未给出名称时，则与直播流 URL 的主机名比较。黑名单条目还会与每个备用 URL 的主机名比较。URL 的路径和查询参数不参与匹配。

`blacklisted_cdns` 没有回退机制：所有直播流的 CDN 都在黑名单中时，主播会被视为离线，不进行录制。`preferred_cdns` 只影响直播流的尝试顺序。

这样模板只需声明自己关心的部分，不会丢掉平台层的默认值。

### 管道：高优先级层整体替换管道 {#管道-高优先级层整体替换管道}

处理管道由 JSON 解析为 `DagPipelineDefinition`。当某一层提供了管道配置时，它会整体替换低优先级层的管道定义（不存在逐步骤合并）。

模板还可以把管道写在 `platform_overrides[platform_name]` 里。它比模板自身顶层的 `pipeline`、`session_complete_pipeline` 和 `paired_segment_pipeline` 更具体，因此解析器会在模板层之后再应用它们，最终由它们优先生效。

参见：

- [后处理指南](../concepts/pipeline.md)

### 平台附加项：JSON 浅合并，`null` 不覆盖 {#平台附加项-json-浅合并-null-不覆盖}

平台提取器选项通过 `platform_extras`（一个 JSON 数据块）传递，采用浅层对象合并：

- 如果两侧都是 JSON 对象，高优先级层的键会覆盖低优先级层的同名键。
- 高优先级层中值为 `null` 的键会被忽略（不产生覆盖）。
- 如果任意一侧不是对象，则高优先级层胜出。

<Callout type="tip" title="如何清除 platform_extras 中的键">

`platform_extras` 使用浅合并，且忽略高优先级层的 `null`。这意味着高优先级层无法通过 `null` “取消”低优先级层的键，只能用一个非 `null` 的值将其覆盖。

</Callout>

## 平台提取器选项（`platform_extras`） {#平台提取器选项-platform-extras}

`platform_extras` 的来源和合并位置如下：

- 平台层：`platform_config.platform_specific_config`
- 模板层：`template_config.platform_overrides[platform_name]`
- 主播层：`streamers.streamer_specific_config.platform_extras`

每一层都会按层级顺序调用同一个合并函数。

<Callout type="tip" title="账号字段不属于平台附加项">

登录凭据信息保存在凭据配置中。任何一层的配置写入（包括 `platform_specific_config` 或 `platform_extras` 内部）只要包含 `cookies`、`refresh_token`、`access_token`、`oauth_token`、`ttwid`、`device_id`、`session_cookies`、`reauth_config`、`last_cookie_check_date`、`last_cookie_check_result`，或 SOOP 的 `username` 和 `password`，都会因校验失败而被拒绝。提取器只会从所选凭据配置中读取这些值。直播间密码（`stream_password`，以及 Bigo 和 TwitCasting 的 `password`）属于直播内容设置，仍会正常保留。

</Callout>

## 凭据来自凭据配置 {#凭据-cookies-refresh-token-单独解析}

Cookies、刷新令牌、访问令牌以及 SOOP 登录信息都保存在归属对应平台的凭据配置中。每个作用域的[凭据选择](#凭据选择-json)决定检查时使用哪些凭据配置；所选凭据配置中的登录信息只会提供给提取器、下载器和弹幕采集模块使用，不会出现在 `MergedConfig` 或序列化的配置接口响应中。参见[账号配置与选择](../concepts/configuration.md#账号配置与选择)。

## 播放器上游代理 {#player-upstream-proxy}

选择 **服务器代理** 后，网页和桌面播放会采用与流地址解析相同的连接方式，即该直播源当前生效的[代理设置](../concepts/configuration.md#choosing-a-proxy)。已添加的主播使用其合并后的生效设置（包含模板和主播层的选择）；其他直播源 URL 在识别到平台时使用该平台的设置，否则使用全局设置。使用账号播放时会沿用解析流地址时的连接方式（包括账号自身的代理设置），因为部分平台会将流地址签名与来源地址绑定。**直连** 则由浏览器直接连接，不经过服务器代理。

在请求 HLS 播放列表、分片和密钥时，服务端会保留原始直播源 URL，避免因 CDN 域名不同而误命中其他代理设置。代理配置更新后会作用于后续请求；但持续传输的 FLV/MPEG-TS 连接需要重新加载播放器才会切换。如果所选代理不可用，播放会直接报错，不会回退到直连。网页播放功能需要前端与后端同步升级。

## 主播覆盖：`streamer_specific_config` {#主播覆盖-streamer-specific-config}

`streamer_specific_config` 是一个无类型 JSON 对象，未知的键会被忽略。

会影响 `MergedConfig` 的键：

- `output_folder`、`output_filename_template`、`output_file_format`
- `min_segment_size_bytes`、`max_download_duration_secs`、`max_part_size_bytes`
- `record_danmu`、`danmu_statistics`、`download_engine`、`extractor`、`streamer_check_delay_ms`、`offline_check_count`、`offline_check_delay_ms`
- `proxy_route`（连接方式对象，见[代理连接 JSON](#proxy-route-json)）
- `stream_selection_config`（JSON 对象）
- `download_retry_policy`（JSON 对象）
- `pipeline`、`session_complete_pipeline`、`paired_segment_pipeline`（JSON 对象）
- `platform_extras`（JSON 对象）

`credential_selection` 用于选择该主播的账号（见下文）。与其他各层一样，这里也会拒绝 `cookies`、`refresh_token` 等账号字段。

<Callout type="tip" title="无效 JSON 会被忽略">

平台、模板和全局记录中的大多数 JSON 字段都会容错解析：解析失败时，解析器会记录一条警告，并回退到默认值或低优先级层的值，而不会中断加载。`streamer_specific_config` 内部同理：如果某个键的值结构不符合预期，只会跳过该键并继承低优先级层的设置，不会导致整次配置解析失败。

`platform_extras` 是例外：它的值会原样读取、不做结构校验，且只要合并的任意一侧不是 JSON 对象，就会直接采用高优先级层的值。因此在这里填入标量或数组时，它会直接替换掉低优先级层累积的附加项，而不会被跳过。

</Callout>

## 引擎与提取器选择 {#引擎与提取器选择}

### `download_engine` {#download-engine}

`download_engine` 是一个字符串，用于选择使用哪份下载引擎配置。它可以是：

- 内置引擎类型字符串（`ffmpeg`、`streamlink`、`mesio`）
- 存放在 `engine_configuration` 表中的自定义引擎配置 ID

请求中也可以传入引擎配置的名称，保存时会换成其 ID，因此之后重命名引擎不影响已有设置。`default_download_engine` 和 `engines_override` 的键同样适用。引用不存在的引擎会返回 `422`；仍被设置使用的引擎无法删除。以前保存的设置如果引用了已不存在的引擎，会回退到内置的 Mesio 引擎。

### `extractor` {#extractor}

`extractor` 用于选择由哪个提取器解析直播流地址。它独立于 `download_engine`，后者只决定解析出的地址如何被拉取。可用取值：

- `auto`（默认）：按 URL 正则注册表分派
- `streamlink`：通过 Streamlink 解析

某一层存储 `NULL` 或空字符串时，表示不指定提取器，继续继承低优先级层的设置。无法识别的名称也会在记录日志后同样被忽略，因此拼写错误只会回退为继承，而不会导致配置解析失败。

### `engines_override`（仅模板层） {#engines-override-仅模板层}

模板可以提供 `engines_override`，它是一个 JSON 对象：

- `engine_id` -> `override_value`

下载开始时，下载管理器会检查所选引擎 ID 是否有对应的覆盖项。如果有，它会：

1. 载入基础引擎配置（内置类型用默认配置，自定义 ID 用数据库中的配置）
2. 以 JSON Merge Patch 语义应用覆盖：嵌套对象按键逐层合并，覆盖中值为 `null` 的键会被删除
3. 为该覆盖创建一个专用的引擎实例，其键包含覆盖内容的哈希，因此它的熔断器状态与未覆盖的引擎相互独立

<Callout type="tip" title="这里的 null 含义不同">

`engines_override` 中把某个键设为 `null` 表示删除该键，而 `platform_extras` 会忽略高优先级层的 `null`。

</Callout>

## 凭据选择 JSON {#凭据选择-json}

请求、响应和备份均通过配置对象中的 `credential_selection` 字段表示凭据选择：在平台配置中它以 JSON 字符串保存，在模板中位于 `platform_overrides[规范平台名]` 内，在主播配置中位于 `streamer_specific_config` 内。这里的平台名区分大小写，必须使用平台配置接口返回的精确名称。

更新时省略 `credential_selection` 会保留已保存的账号选择和账号用途。传入 `{ "mode": "inherit" }` 会将两项都重置为继承。两项都继承时，响应中会省略 `credential_selection`。如需继承账号，只在采集弹幕时使用该账号，可在模板对应平台的覆盖或主播配置中这样设置。

```json
{
  "credential_selection": {
    "mode": "inherit",
    "usage": { "extraction": false, "media": false, "danmu": true }
  }
}
```

当 `mode` 为 `inherit`、`fixed` 或 `pool` 时，可在与 `mode` 同一级添加 `usage` 对象。设置时须同时提供三个布尔值，分别控制开播检测与流提取（`extraction`）、录制与播放请求（`media`）和弹幕采集（`danmu`）。系统依次查找主播、模板中平台名完全匹配的覆盖和平台，采用第一组明确设置的用途。提交的选择中省略 `usage`，即使换了账号也会整组继承用途。各层都未设置时，采用 `GET /api/credentials/capabilities` 返回的平台 `default_usage`。`mode` 为 `none` 时不能传入 `usage`。

例如，以下账号池会继承账号用途。

```json
{
  "credential_selection": {
    "mode": "pool",
    "credential_ids": ["profile-uuid-a", "profile-uuid-b"],
    "strategy": "priority",
    "failover": true,
    "max_attempts": 3,
    "anonymous_fallback": false
  }
}
```

其他可用策略包括 `{ "mode": "none" }`、`{ "mode": "inherit" }` 和 `{ "mode": "fixed", "credential_id": "profile-uuid-a" }`。账号池支持 `priority` 或 `round_robin` 策略，要求有序的 `credential_ids` 列表非空且无重复，总尝试次数范围为 1–10。省略 `strategy`、`failover`、`max_attempts` 和 `anonymous_fallback` 时，默认值依次为 `priority`、`true`、`3` 和 `false`。将 `anonymous_fallback` 设为 `true` 后，如果池中所有账号均不可用或尝试失败，检查会回退到匿名请求。仅包含单个账号的账号池也是合法的。未知的模式或字段会被拒绝。如果引用了不存在的凭据配置或归属其他平台的凭据配置，请求会报错并返回 HTTP 409（`CREDENTIAL_REFERENCE_INACCESSIBLE`），同时列出引用了该凭据的配置。已禁用的凭据配置仍可保留引用，但执行时不可用。已被引用的凭据配置无法删除：删除请求会报错并返回 HTTP 409（`CREDENTIAL_PROFILE_REFERENCED`），同时列出引用它的配置。当主播的 URL 变更并切换到其他平台时，该主播原有的凭据选择会被清除，并在新平台上改为继承（即使本次请求中再次提交了旧选择）；删除主播时，其凭据引用会立即解除。参见[选择和继承](../concepts/configuration.md#账号配置与选择)。

在 `streamlink` 平台上，只有主播可以通过 `none` 或 `fixed` 覆盖账号选择。如果在平台层或模板的 `platform_overrides["streamlink"]` 中保存凭据选择，或为 Streamlink 主播配置账号池，请求都会报错并返回 HTTP 422（`CREDENTIAL_SELECTION_PER_STREAMER`）。导入备份时，这类选择会自动迁移到各个 Streamlink 主播上。继承账号的 Streamlink 主播，会自动使用 `sites` 列表匹配其 URL 的凭据配置；若无匹配项，则不使用账号。创建和更新凭据配置时均可传入 `sites`（更新时省略则保留原值）；仅 Streamlink 凭据配置支持该字段，无效的网站条目会报错并返回 HTTP 422，已被其他凭据配置占用的网站会报错并返回 HTTP 409（`CREDENTIAL_SITE_TAKEN`）并指明占用方。对于 Streamlink 主播，`GET /api/credentials/selection` 还会返回 `site` 信息，包含该主播的主机名、决定其继承账号的匹配网站，以及 `sites` 涵盖该主机名的所有凭据配置。参见 [Streamlink 账号](../concepts/configuration.md#streamlink-accounts)。

## 代理连接 JSON {#proxy-route-json}

每个作用域的代理设置均以 `proxy_route` 表示：在全局、平台和模板配置中它是顶层字段，在主播配置中它是 `streamer_specific_config` 内的键，同时也用于凭据配置（创建、编辑及扫码登录创建时）、通知渠道（邮件除外）以及上传步骤（`rclone`、`rship`、`baidupcs`）。

```json
{ "proxy_route": { "kind": "proxy", "id": "proxy-uuid" } }
```

`kind` 支持 `inherit`、`direct`、`system` 和 `proxy`；仅当 `kind` 为 `proxy` 时需要提供 `id`，即某个[已保存代理](../api/index.md#proxies)的 ID。未知的 `kind` 和多余字段会被拒绝。全局设置不能设为 `inherit`（否则返回 HTTP 422 `PROXY_ROUTE_INVALID`）。对于凭据配置，`inherit` 表示跟随调用该凭据的录制任务所生效的代理设置。更新时省略 `proxy_route` 或传入 `null` 会保留原有设置，传入 `{ "kind": "inherit" }` 则会将其重置为继承。处于继承状态的主播在响应中不包含 `proxy_route`。引用不存在的代理会报错并返回 HTTP 422（`PROXY_NOT_FOUND`）。优先级规则见[选择连接方式](../concepts/configuration.md#choosing-a-proxy)。

旧的 `proxy_config` 对象已不再读取。无论是在全局、平台或模板配置中，还是在 `streamer_specific_config` 或模板的 `platform_overrides` 内，只要请求仍设置了该字段，都会报错并返回 HTTP 422（`PROXY_CONFIG_REPLACED`），以免客户端在不知情的情况下丢失代理设置；仅当值为 `null` 时才会被接受并忽略，空字符串 `""` 同样会被拒绝。在“已保存代理”功能推出前导出的旧版备份仍可能包含该字段，导入时会[自动转换](../operations/backup-restore.md#proxies-in-backups)。
