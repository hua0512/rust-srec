# API 密钥与 MCP

Rust-Srec 支持用于程序化访问的长期 **API 密钥**，并内置 **MCP（Model Context Protocol）服务器**。借助其提供的工具，Claude、Cursor 等 AI 助手可以查询录制记录、分析弹幕并管理配置。

## API 密钥

API 密钥是短期 JWT 会话令牌之外的另一种认证凭据。每把密钥归属于创建它的用户，继承该用户的权限，并受自身访问级别限制：

| 访问级别 | REST API | MCP 工具 |
|---|---|---|
| `read_only` | 仅允许经过批准的非敏感查询 | 录制会话/弹幕、聚合统计、通知事件与健康诊断 |
| `full` | 所有请求 | 所有工具，包括修改配置 |

密钥形如 `srec_<64 位十六进制字符>`。服务端只存储 SHA-256 哈希；原始密钥仅在创建时显示一次，之后无法找回。

### 管理密钥

在 Web 界面中打开 **设置 → API 密钥**，即可创建、查看、撤销密钥，并复制现成的 MCP 客户端配置。

通过 REST API 管理（以下三个接口要求使用 JWT 会话认证；API 密钥不能管理 API 密钥）：

```bash
# 创建（原始密钥只返回这一次）
curl -X POST http://localhost:12555/api/auth/api-keys \
  -H "Authorization: Bearer <access-token>" \
  -H "Content-Type: application/json" \
  -d '{"name":"ai assistant","access_level":"read_only","expires_at":null}'

# 列表（仅元数据，绝不包含原始密钥）
curl http://localhost:12555/api/auth/api-keys \
  -H "Authorization: Bearer <access-token>"

# 撤销
curl -X DELETE http://localhost:12555/api/auth/api-keys/<key-id> \
  -H "Authorization: Bearer <access-token>"
```

`expires_at` 为可选的 Unix 毫秒时间戳；`null` 表示永不过期。撤销立即生效。

### 使用密钥

密钥必须作为 Bearer 令牌发送：

```bash
curl http://localhost:12555/api/sessions \
  -H "Authorization: Bearer srec_..."
```

无论访问级别如何，以下限制始终生效：

- API 密钥不能调用上述密钥管理接口、`POST /api/auth/change-password` 或 `POST /api/auth/logout-all`。
- 只读密钥不能获取配置、主播覆盖配置、已保存的代理、任务记录、预设、引擎、通知渠道、备份，以及其他可能包含已存凭据或运维机密的响应。
- 只读密钥可以读取需要认证的健康详情与录制媒体。下载、日志和 `/api/parse/danmu/ws` WebSocket、流代理请求、日志配置和归档路由需要 `full` 权限。
- 被禁用的用户、或处于强制改密状态的用户，其密钥会被拒绝。

媒体、流代理以及下载、日志和 `/api/parse/danmu/ws` WebSocket 路由接受绑定会话的 JWT 或具有所需权限的 API 密钥，遵循 [REST API 认证](./index.md#刷新与撤销) 中的 `Authorization: Bearer` 优先与 `?token=` 回退规则。优先使用请求头，因为 URL 可能进入浏览器历史记录和代理访问日志。

下载、日志和 `/api/parse/danmu/ws` WebSocket 每五秒重新验证一次凭据，单次查询超时时间为三秒。日志归档下载授权会保留签发时的会话或密钥身份，并在一次性使用该授权下载时再次校验身份有效性。撤销浏览器会话不会撤销单独管理的 API 密钥，需要另行撤销。

## MCP 服务器

后端在以下地址提供 MCP **streamable HTTP** 传输：

```
http://<host>:<port>/api/mcp
```

认证方式与 REST API 相同（`Authorization: Bearer srec_...`）。`read_only` 密钥可以查看录制会话与弹幕、处理管道聚合统计、通知事件和系统健康状态。修改状态、向外部发起链接解析，以及暴露已存配置的工具需要 `full` 权限。

### 客户端配置

大多数 MCP 客户端接受如下 JSON 配置：

```json
{
  "mcpServers": {
    "rust-srec": {
      "url": "http://localhost:12555/api/mcp",
      "headers": {
        "Authorization": "Bearer srec_YOUR_API_KEY"
      }
    }
  }
}
```

- **Claude Code**：`claude mcp add --transport http rust-srec http://localhost:12555/api/mcp --header "Authorization: Bearer srec_..."`
- **Cursor**：将上述 JSON 加入 `.cursor/mcp.json`（项目级）或 `~/.cursor/mcp.json`（全局）。
- 其他支持 MCP streamable HTTP 的客户端配置方式相同。

### 工具分组

工具与 REST API 一一对应，并在进程内直接调用相同的服务，因此校验与配置热更新行为完全一致：

| 分组 | 示例 | 用途 |
|---|---|---|
| `config_*`、`template_*`、`engine_*` | `config_get_global`、`config_update_global`、`template_create` | 读取和修改“全局 → 平台 → 模板 → 主播”配置层级 |
| `proxy_list` | `proxy_list` | 列出已保存的代理及其地址、用户名和使用情况，用于查找 `proxy_route` 引用的 ID；从不显示密码。代理需在 Web 界面或 REST API 中创建和编辑。 |
| `streamer_*`、`filter_*` | `streamer_list`、`streamer_create`、`filter_create` | 管理监控的主播与录制过滤器 |
| `session_*` | `session_list`、`session_danmu_statistics`、`session_read_danmu` | 查看录制会话、分段、弹幕统计与原始弹幕 XML（按字节分页） |
| `pipeline_*`、`job_preset_*` | `pipeline_stats`、`pipeline_retry_job`、`pipeline_list_dags` | 观察与操作后处理管道 |
| `notification_*` | `notification_list_channels`、`notification_test_channel` | 管理通知渠道与订阅 |
| `system_*`、`parse_url` | `system_health`、`parse_url` | 诊断与直播链接解析 |

分析弹幕时优先使用 `session_danmu_statistics`（总数、速率时间序列、发言排行、词频统计）；只有当助手需要实际聊天文本时，才使用 `session_list_danmu_files` + `session_read_danmu`。

`session_read_danmu` 会在请求的字节上限内返回完整的 UTF-8 字符（默认 65,536 字节，最大 262,144 字节）。请使用返回的 `next_offset` 继续分页读取；单个 XML 节点可能跨页拆分。建议将读取上限设为至少 4 字节，以确保任意单个字符都能容纳。以下情况会返回错误：读取上限为 0、起始偏移落在多字节字符中间、剩余上限不足以容纳下一个字符，或请求区间内存在无效或不完整的 UTF-8 字节序列。历史损坏文件不会自动修复；仍在写入中的文件可能需要稍后重试。

涉及配置信息的工具组（`config_*`、`template_*`、`engine_*`、`proxy_list`、`streamer_*`、`filter_*`、处理管道/任务预设与执行详情工具、通知渠道/订阅工具，以及 `parse_url`）即使只读取也需要 `full` 密钥。平台 Cookie 与凭据配置已移至 `/api/credentials`（不通过 MCP 暴露），但这些工具仍会读取或修改处理器配置、通知凭据、已保存代理的元数据，以及 `parse_url` 返回的带签名流地址数据。

## 安全注意事项

- 请像保管密码一样妥善保管 API 密钥：存放在密钥管理工具中，切勿写入共享配置或提交到源码仓库。
- 除非助手确实需要配置或运维详情，否则优先使用 `read_only` 密钥；实验用途的密钥建议设置过期时间。
- 工具或机器停用时请立即撤销密钥；撤销完成后，滞后的并发缓存写入也不会再放行后续请求。
- 当 `AUTH_DISABLED=true`（仅限回环地址的开发模式）时，`/api/mcp` 与其余 API 一样不做认证。
