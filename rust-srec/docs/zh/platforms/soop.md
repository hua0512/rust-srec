# SOOP

[SOOP](https://www.sooplive.co.kr) 是韩国直播平台，前身为 AfreecaTV。

## URL 格式

```
https://play.sooplive.co.kr/{channel_id}
https://play.sooplive.com/{channel_id}
https://play.afreecatv.com/{channel_id}
https://ch.sooplive.co.kr/{channel_id}
https://ch.sooplive.com/{channel_id}
https://m.sooplive.co.kr/{channel_id}
https://m.sooplive.com/{channel_id}
```

除 `play.*` 外，也支持 `ch.*`（频道页）和 `m.*`（移动端）子域名，以及包含直播编号的播放页 URL：

```
https://play.sooplive.com/{channel_id}/{broadcast_number}
```

## 功能

- ✅ HLS 流，支持多清晰度（`original`、`hd4000`、`hd`、`sd` 等）
- ✅ 支持需要登录的直播（账号或 Cookie）
- ✅ 支持密码房
- ✅ 弹幕采集（游客 WebSocket：公屏聊天与礼物）
- ❌ 发送弹幕（仅支持接收）

## 配置

平台选项位于 **设置** → **平台** → **SOOP**。**公开房间无需任何配置**。

| 选项 | 默认 | 说明 |
|------|------|------|
| **直播密码**（`stream_password`） | 空 | 密码锁房的默认密码，可在主播 URL 中用 `?pwd=...` 覆盖。 |
| **标题变化时分段**（`split_on_title_change`） | 关闭 | 直播标题发生变化时切分并开启新的录制文件（需同时开启 **录制弹幕**）。详见[标题变化时分段](./index.md#split-on-title-change)。 |

需要登录的直播（例如 19+ 直播间）需配置一个填写了 SOOP 用户名和密码、或粘贴了 Cookie 的[账号配置](../concepts/configuration.md#账号配置与选择)；对于长期受限的频道，建议优先使用 Cookie。详见下方 **认证**。

### 密码锁房

1. 在平台（或主播）配置中填写 `stream_password`，**或**
2. 在主播 URL 后追加 `?pwd=密码`（URL 中的密码优先于平台默认值）。

未提供密码时，锁房会因私密内容限制而检测失败。

### 弹幕

为主播开启弹幕后：

- **会记录**：公开房间的公屏聊天与礼物（气球、巧克力、超级聊天、订阅等）；通过游客 WebSocket 接收，无需账号。
- **不支持**：发送弹幕、各类进房提示消息。

需要登录才能观看的成人直播间，必须先配置带 Cookie 的账号配置（或填写用户名和密码以解锁视频），才能获取聊天信息。

<Callout type="info">

- **清晰度**：各公开清晰度会在开始下载前按需使用短时有效的 AID 密钥解析。
- **认证**：对于需要登录的直播，请添加填写了用户名和密码的账号配置。会话 Cookie 会通过 SOOP 的个人账户信息接口进行校验，失效时自动重新登录并将新会话写回该账号配置，供后续检测复用；你也可以直接在账号配置中手动粘贴 Cookie。即使保存新会话失败，本次检测仍会成功，并发送通知提示。
- **网络**：在不受支持的地区，SOOP 常返回 GDPR 地区限制占位响应（`RESULT=0` 且 `GDPR=true`），而非真实直播信息。请使用韩国网络或[代理](../concepts/configuration.md#proxies)；rust-srec 会将此类响应报告为地区限制错误，而不是“离线”。
- **录制**：SOOP 播放列表中的“preloading”占位分段会被自动跳过，不会写入录制文件。

</Callout>

## 独立账号凭据

每个 SOOP 账号配置都独立保存各自的登录信息；更新或重新登录其中一个账号，不会影响其他账号的登录信息。使用[固定账号或账号池](../concepts/configuration.md#账号配置与选择)来决定录制时使用哪个账号。
