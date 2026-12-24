# REST API

Rust-Srec 在 `/api` 下提供 JSON REST API。运行中的后端会实时生成与当前构建版本完全对应的权威 OpenAPI 文档。

- 默认地址：[Swagger UI](http://localhost:12555/api/docs) 与 [OpenAPI JSON](http://localhost:12555/api/docs/openapi.json)

Swagger 属于正在运行的 Rust-Srec 后端，并不位于 `docs.srec.rs` 文档域名下。

## 认证

大多数路由要求 `Authorization: Bearer <token>` 请求头。登录会返回短期访问令牌和有效期更长、会轮换的刷新令牌。

### 首次登录

初始账号为 `admin` / `admin123!`，在调用其他受保护接口前必须修改密码。

桌面应用的内置后端不接受该默认密码，请改为在桌面应用的 **API 密钥** 中创建密钥（参见 [API 密钥与 MCP](./api-keys-mcp.md)）。

```bash
curl -X POST http://localhost:12555/api/auth/login \
  -H "Content-Type: application/json" \
  -d '{"username":"admin","password":"admin123!","device_info":"API quickstart"}'
```

响应包含以下字段：

```json
{
  "access_token": "...",
  "refresh_token": "...",
  "token_type": "Bearer",
  "expires_in": 3600,
  "refresh_expires_in": 604800,
  "roles": ["admin"],
  "must_change_password": true
}
```

使用返回的访问令牌替换默认密码：

```bash
curl -X POST http://localhost:12555/api/auth/change-password \
  -H "Authorization: Bearer <access-token>" \
  -H "Content-Type: application/json" \
  -d '{"current_password":"admin123!","new_password":"<unique-new-password>"}'
```

然后使用新密码重新登录，并使用新的访问令牌。`must_change_password` 为 `true` 时，其他受保护路由会返回 `403 PASSWORD_CHANGE_REQUIRED`。

### 调用受保护接口

```bash
curl http://localhost:12555/api/streamers \
  -H "Authorization: Bearer <access-token>"
```

### 刷新与撤销

`POST /api/auth/refresh` 接收 `{"refresh_token":"..."}`，在同一登录会话内轮换令牌对。请保存新返回的刷新令牌，并串行发送刷新请求，包括来自其他浏览器标签页的请求。重复使用已使用过的刷新令牌通常会撤销该用户的全部会话；详见[重用策略](../operations/security.md#刷新令牌轮换)。

`POST /api/auth/logout` 使用相同请求体，仅撤销该会话的访问令牌与刷新令牌。也可以在 `Authorization` 请求头中发送当前会话的 JWT：即使刷新令牌记录已被清理，服务端仍能据此撤销该 JWT 对应的会话。只要提供了请求头，凭据就必须有效，API 密钥不能充当此可选会话凭据。已认证的 `POST /api/auth/logout-all` 会撤销该用户的全部会话。修改密码会以原子操作一并撤销所有已有会话，需要重新登录；成功导入配置同样会撤销登录会话与刷新令牌。

未绑定登录会话的访问令牌会被拒绝；请使用有效的刷新令牌换取绑定会话的新令牌对，或重新登录。`GET /api/auth/sessions` 列出当前有效的刷新令牌记录：轮换后 ID 可能改变；刷新令牌已过期或已清理的会话，即使访问令牌仍有效，也可能不在列表中。

媒体、流代理、直接下载的文件与 WebSocket 路由（`/api/direct-downloads/{id}/files/{index}`、`/api/direct-downloads/ws`）以及下载、日志和实时弹幕（`/api/parse/danmu/ws`）WebSocket 路由优先使用 `Authorization: Bearer` 请求头，仅在缺少该请求头时使用 `?token=`；无效或格式错误的请求头不会回退到查询参数。只读 API 密钥可读取健康详情和录制媒体；直接下载路由、下载/日志/`/api/direct-downloads/ws`/`/api/parse/danmu/ws` WebSocket（均每五秒重新验证凭据）、流代理和日志配置/归档路由需要 `full` 权限。详见 [API 密钥与 MCP](./api-keys-mcp.md)。

访问令牌、刷新令牌、Cookie 和平台凭据都应按敏感信息处理，不要写入日志或源代码仓库。

## 路由分组

| 前缀 | 用途 | 认证 |
|---|---|---|
| `/api/health` | 存活、就绪、空闲状态与依赖状态 | 混合；`/live` 与 `/idle` 公开 |
| `/api/auth` | 登录、刷新、退出、改密与会话 | 混合；以 Swagger 为准 |
| `/api/streamers` | 主播增删改查、检查、过滤器与批量操作 | Bearer 令牌 |
| `/api/config` | 全局/平台配置与备份导入导出 | Bearer 令牌 |
| `/api/templates` | 可复用配置模板 | Bearer 令牌 |
| `/api/engines` | 下载引擎实例 | Bearer 令牌 |
| `/api/sessions` | 录制会话 | Bearer 令牌 |
| `/api/pipeline` | 工作流、任务、处理管道预设、执行与产物 | Bearer 令牌 |
| `/api/job` | 任务预设 | Bearer 令牌 |
| `/api/notifications` | 通知渠道、订阅、偏好与事件 | Bearer 令牌 |
| `/api/credentials` | 凭据配置、选择状态、验证、刷新与二维码登录 | Bearer 令牌 |
| `/api/proxies` | 已保存的代理、连通性测试和生效的代理设置 | Bearer 令牌；API 密钥需 `full` 权限 |
| `/api/parse` | URL 与元数据解析（含直接 FLV/M3U8 流） | Bearer 令牌 |
| `/api/direct-downloads` | FLV 与 HLS (M3U8) 一次性探测、直接下载、文件访问与实时进度 WebSocket | Bearer 令牌；API 密钥需 `full` 权限 |
| `/api/tools/baidupcs` | BaiduPCS-Go 账号状态、登录与退出 | Bearer 令牌 |
| `/api/tools/aliyunpan` | Aliyunpan 账号状态、两步 OAuth 登录、网盘切换与退出 | Bearer 令牌 |
| `/api/tools/clouddrive2` | CloudDrive2 连接：`POST` `status` 检查已保存的连接，`connect` 检查并保存服务器地址与 API 令牌，`disconnect` 删除连接。响应从不包含令牌。 | Bearer 令牌 |
| `/api/tools/openlist` | 为 STRM 链接签名的 AList/OpenList 连接：`POST` `status`、`connect` 和 `disconnect`，用法与 CloudDrive2 相同。响应从不包含令牌。 | Bearer 令牌 |
| `/api/mcp` | MCP 服务（Streamable HTTP） | Bearer 令牌；见 [API 密钥与 MCP](./api-keys-mcp.md) |
| `/api/downloads`、`/api/logging`、`/api/media`、`/api/stream-proxy` | 实时或媒体访问 | 因路由而异；查看 Swagger |

请求和响应字段应以生成的 OpenAPI 文档为准，不要仅根据本页摘要猜测。

平台、模板和主播的写入请求通过 [`credential_selection`](../reference/configuration-overrides.md#凭据选择-json) 对象选择账号，其中引用 `/api/credentials` 中的凭据配置。平台和模板配置中旧的 `cookies` 字段会被拒绝，并返回 `422`（`COOKIES_REPLACED`）。

## 代理 {#proxies}

`/api/proxies` 管理代理设置所引用的[已保存代理](../concepts/configuration.md#saved-proxies)。所有请求（包括读取）都要求 API 密钥具有 `full` 权限。响应会显示代理的 `username` 以及是否保存了密码（`has_password`），但从不返回密码。

| 请求 | 用途 |
|---|---|
| `GET /api/proxies` | 列出已保存的代理及 `usage_count`（引用各代理的设置数量） |
| `GET /api/proxies/{id}` | 单个代理及其 `references`：引用它的 `global`、`platforms`、`templates`、`streamers`、`accounts`、`notification_channels`、`job_presets` 和 `pipelines` |
| `POST /api/proxies` | 按 `name`、`url`（`http`、`https`、`socks5` 或 `socks5h`，写成 `scheme://host[:port]`）以及可选的 `username` 和 `password` 创建 |
| `PATCH /api/proxies/{id}` | 携带 `expected_version` 编辑。省略 `password` 会保留原密码；`"username": null` 会移除登录信息。 |
| `DELETE /api/proxies/{id}` | 删除，可附带 `expected_version` 查询参数 |
| `POST /api/proxies/test` | 通过已保存的代理（`proxy_id`，可附带修改后的字段）或未保存的 `url`，请求一次某个 `platform` 的首页或 `target_url`。返回 `ok`、`status`、`latency_ms` 和 `error` 类型；时限为 10 秒。 |
| `GET /api/proxies/system` | 服务器启动时检测到的环境变量代理，不含登录信息 |
| `GET /api/proxies/effective` | 某个作用域当前的连接方式以及由哪项设置决定：`scope_type`（`global`、`platform`、`template`、`streamer` 或 `account`）、`scope_id`，模板还可附带 `platform_id` |

冲突返回 `409`，错误码包括 `PROXY_NAME_TAKEN`、`PROXY_DUPLICATE`（另一个代理使用了相同的地址和用户名）、`PROXY_STALE_VERSION`，或在删除仍在使用的代理时返回 `PROXY_REFERENCED`（并在 `details.references` 中列出引用方）。地址或登录信息无效时返回 `422`（`PROXY_INVALID`）。

全局、平台、模板、主播、账号、通知渠道（邮件除外）和上传步骤（`rclone`、`rship`、`baidupcs`、`aliyunpan`）的写入请求通过 [`proxy_route`](../reference/configuration-overrides.md#proxy-route-json) 对象选择代理。旧的 `proxy_config` 字段会被拒绝，并返回 `422`（`PROXY_CONFIG_REPLACED`）。

## 直接下载 {#direct-downloads}

`/api/direct-downloads` 用于管理[一次性 FLV 与 HLS（M3U8）直接下载](../guides/direct-downloads.md)。使用 API 密钥访问任何接口（包括读取、WebSocket 与文件下载）均需 `full` 权限。响应只返回已配置的请求头名称（`header_names`、`has_custom_headers`），从不返回明文请求头内容。

| 请求 | 用途 |
|---|---|
| `POST /api/direct-downloads` | 启动单条直接下载（返回 **201 Created**）；支持 `url`、可选 `name`、`format`（`auto`、`flv`、`hls`）、`headers`、`proxy_route`、`engine_id`（Mesio 或 FFmpeg）、输出覆盖项、分段上限与 `pipeline_preset_id` |
| `POST /api/direct-downloads/batch` | 单次最多提交 50 条直接下载并返回逐条结果 |
| `POST /api/direct-downloads/probe` | 探测流 URL 的格式（`flv` / `hls`）、直播或点播状态、响应元信息、建议名称及 M3U8 主播放列表变体 |
| `GET /api/direct-downloads` | 分页查询直接下载，支持按 `status` 筛选与字面子串 `search` |
| `GET /api/direct-downloads/stats` | 按状态汇总任务数量与当前总下载速率 |
| `GET /api/direct-downloads/{id}` | 查询单条直接下载，运行中会叠加实时进度指标 |
| `POST /api/direct-downloads/{id}/cancel` | 平稳中止进行中的下载并封口已写入的输出文件 |
| `POST /api/direct-downloads/{id}/retry` | 重试 `FAILED` 或 `CANCELLED` 状态的下载，可按需替换 `url`、`format`、`headers`、`proxy_route` 或 `engine_id`（省略 `headers` 会沿用原保存的请求头，传入 `{}` 会清空） |
| `DELETE /api/direct-downloads/{id}` | 删除非运行状态的下载记录；附带 `?delete_files=true` 可同时删除磁盘上的输出文件 |
| `GET /api/direct-downloads/{id}/files/{index}` | 支持 Range 的已完成输出文件访问；附带 `?download=1` 返回 `Content-Disposition: attachment` 触发保存 |
| `GET /api/direct-downloads/ws` | JSON WebSocket，推送 `snapshot`、`created`、`updated`、`progress` 与 `deleted` 事件 |

`POST /api/parse` 与 `POST /api/parse/batch` 也新增可选的 `headers` 与 `format`（`auto`、`flv`、`hls`）字段，用于直接播放 FLV 与 M3U8 流（`headers` 不可与 `credential_id` 同时使用）。

## 创建响应与任务进度

创建主播、模板、引擎、过滤器、通知渠道、已保存代理（`POST /api/proxies`）、任务预设、处理管道预设和处理管道时，接口返回 **201 Created**，响应体仍是已创建资源的 JSON。克隆模板和任务预设也会返回 201 及新资源。客户端应接受成功的 2xx 状态，不应要求所有 JSON 响应都必须是 200。

请使用 `GET /api/pipeline/jobs/{id}/progress` 获取任务最新的处理器进度快照；没有快照时返回 `404`。快照中的可选字段 `phase` 表示当前子阶段（遇到未知取值时按正常处理对待）：

- `preparing`：BaiduPCS、rclone 或 rship 上传任务尚未开始发送任何文件数据时（包括首次传输前列举目标目录期间）
- `finalizing`：FFmpeg 写完最后一帧后重写输出文件时，或 rclone、rship 上传已发送完所有字节、正在等待目标端确认文件时
- `retrying`：上传任务正在等待重试时

此外，`current_file` 给出正在处理的文件名（不含目录路径）。上传在首次尝试失败后，`attempt` 和 `max_attempts` 表示本次任务运行内的尝试次数，与任务的整体重试次数无关。

逐步骤的 `progress` 字段由 `GET /api/pipeline/dag/{id}` 返回（同时返回的还有 `job_status`，以及采用 Unix 毫秒时间戳表示的 `started_at` 和 `retry_after`），不会出现在任务列表、任务详情或处理管道创建摘要中。不会再执行自动重试时（包括已取消或已失败的工作流），`retry_after` 为 `null`。每个步骤的 `progress` 是其运行中任务的快照，结构与 `GET /api/pipeline/jobs/{id}/progress` 返回的一致，但 `raw` 始终为 `null`。只有当步骤的任务正在运行且已上报进度时，`progress` 才有值，因此 `null` 并不表示进度为 0%。

`GET /api/pipeline/dag/{id}`、`GET /api/pipeline/dags` 和 `GET /api/pipeline/dag/{id}/stats` 返回的 `progress_percent` 会将每个已完成的步骤按 100% 计入，运行中的步骤则按其上报的进度计入。失败、已取消和等待中的步骤不计入，因此失败或已取消的工作流仍会显示已完成的部分。对于不存在的工作流，`GET /api/pipeline/dag/{id}/stats` 返回 `404`。

## 搜索筛选

处理管道任务、录制会话、媒体产物、通知事件、任务预设和处理管道预设的 `search` 参数按字面子串匹配。`%`、`_` 和 `\` 都是普通字符，不是搜索通配符或转义语法。例如，`audio_extract` 不会匹配 `audioXextract`，`%` 只会找到含百分号的值。按输入原样发送搜索文本，并对查询参数进行正常 URL 编码即可，无需额外转义。

ASCII 字母不区分大小写，非 ASCII 字符保留 SQLite 原有的大小写敏感行为，因此 `Ä` 与 `ä` 仍是不同字符。按会话标题和通知内容搜索时，仍会直接检索数据库中存储的原始 JSON 文本（包括字段名及 JSON 转义）。搜索会与接口的其他筛选条件共同生效，结果总数和媒体大小汇总也使用与列表分页相同的匹配规则。

## 错误

API 错误使用统一结构：

```json
{
  "code": "VALIDATION_ERROR",
  "message": "便于阅读的错误说明",
  "details": {}
}
```

没有额外信息时会省略 `details`。常见状态码为：`400` 输入无效、`401` 凭据缺失或过期、`403` 账号禁用或要求改密、`404` 资源不存在、`409` 冲突、`422` 校验失败、`429` 登录失败次数过多、`500` 内部错误、`503` 依赖不可用。

`POST /api/auth/login` 在按账号或按来源地址的失败配额用尽后会返回 `429`（`TOO_MANY_REQUESTS`）及 `Retry-After` 响应头；默认配额、窗口配置及反向代理归属说明详见[登录限流](../reference/environment.md#登录限流)。超过 128 个字符的用户名会在检查配额前直接返回 `400`（按字符而非字节计算，非拉丁文名称不会因此吃亏）；导入配置时也会应用同一限制。

删除仍被主播使用的模板会返回 `409`（`TEMPLATE_IN_USE`），`details.streamer_count` 为使用它的主播数；为 `0` 时表示只有正在移除的主播仍在使用它。删除或重命名仍被已保存处理管道按名称引用的任务预设或工作流会返回 `409`（`PRESET_IN_USE`），`details.references` 中每项对应一个引用方，包含其 `kind`（`global`、`platform`、`template`、`streamer` 或 `workflow`）、`id`、`name`，以及是否正在移除（`removing`）。删除仍被设置使用的下载引擎会返回 `409`（`ENGINE_IN_USE`），`details.references` 格式相同。

`POST /api/tools/clouddrive2/connect` 检查未通过时不会保存任何内容：CloudDrive2 在该服务器地址没有响应时返回 `502`（`CLOUDDRIVE2_UNREACHABLE`），CloudDrive2 不接受该 API 令牌时返回 `422`（`CLOUDDRIVE2_TOKEN_REJECTED`），有具体原因时会附在 `details.reason` 中。服务器地址无效，或令牌为空、含有可见 ASCII 字符以外的字符时，返回 `422`（`VALIDATION_ERROR`）。

`POST /api/tools/openlist/connect` 的行为相同：该服务器地址没有 AList 或 OpenList 响应时返回 `502`（`OPENLIST_UNREACHABLE`），并附上 `details.reason`；令牌不是服务器自身的 API 令牌时返回 `422`（`OPENLIST_TOKEN_REJECTED`）；服务器地址或令牌无效时返回 `422`（`VALIDATION_ERROR`）。

客户端应根据 HTTP 状态码和错误 `code` 进行逻辑判断，不要解析面向用户的 `message` 文本。

## 兼容性与部署

`POST /api/parse/batch` 每次最多接受 100 个 URL；`DELETE /api/sessions/batch` 每次最多接受 100 个会话 ID。超限数组会在处理任何项目之前返回 `422`，更大的任务应拆成多次请求；空数组仍有效。登录设备描述在日志和新存储的令牌中最多保留 256 个 Unicode 字符，刷新后的令牌继承的描述同样受此限制。

内部数据库、文件系统、已存储 JSON 和凭据错误只会返回通用提示，不会在响应中暴露后端内部诊断信息；安全的请求校验错误则保留可读说明。凭据刷新需要重新登录时返回 `422`（错误码 `PLATFORM_AUTHENTICATION_REQUIRED`）；平台限流时返回 `429` 并附带 `Retry-After` 响应头；其他来自外部平台的错误则返回通用错误。

API 路径没有版本前缀。请固定后端镜像或二进制版本，把配套 OpenAPI JSON 与生成的客户端一并保存，并在升级前测试。不兼容变更会记录在[发布说明](../release-notes/)中。

网络部署应在反向代理处终止 TLS、限制 API 访问来源，非必要时不要公开 Swagger。参见[安全](../operations/security.md)和[生产部署](../operations/production.md)。
