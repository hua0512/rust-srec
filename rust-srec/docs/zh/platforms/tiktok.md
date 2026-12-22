# TikTok

[TikTok LIVE](https://www.tiktok.com/live) 是 TikTok 的直播服务。

## URL 格式

```
https://www.tiktok.com/@{用户名}/live
```

`@用户名` 即频道 ID，主播下播后仍可继续监控。

## 功能

- ✅ FLV、HLS 与 MPEG-DASH 流
- ✅ 多画质（原画、1080p60、720p、540p、360p、纯音频），含 AVC 与 HEVC 变体
- ✅ 弹幕采集（通过 webcast WebSocket 获取聊天、表情与礼物）
- ✅ 通过弹幕连接检测直播结束
- ❌ 需登录 / 仅订阅者可见的直播间

## 批量检测<Badge type="tip" text="Premium" />

TikTok 批量检测现已在面向捐赠者的 [Premium](/premium) 版本中提供，用于提升多主播场景下的开播监测效率。

## 配置

平台选项位于 **设置** → **平台** → **TikTok**。公开直播间 **无需任何配置**。

| 选项 | 默认值 | 说明 |
|------|--------|------|
| **API 模式**（`api_mode`） | `auto` | `auto` 优先使用无需签名的 `api-live/user/room` JSON 接口，失败时回退至解析直播页 HTML；`web` 和 `html` 则强制指定其中一种方式。 |
| **强制原画质量**（`force_origin_quality`） | 关闭 | 当 TikTok 以 FLV 或 HLS 提供 `origin` 画质时，仅保留该画质。若 `origin` 仅以 DASH 提供，则会保留所有画质，即使 **首选格式** 中已将 `dash` 排在第一位。 |

<Callout type="info">

- **认证**：无需 Cookie。弹幕采集会自动注册临时 `ttwid` 会话；浏览器 Cookie 为可选项。
- **地区限制**：部分直播间在某些地区不可用。若提示地区限制，请使用代理（见[代理](../concepts/configuration.md#proxies)）。
- **弹幕**：采集聊天、纯表情消息和礼物。连击礼物会随连击过程逐次记录，因此一次连击可能对应多条礼物记录。每条的 `giftcount` 只包含新增的数量，相加即为总数。每个礼物都会记录金币[价格](../guides/danmu.md#gift-prices)，以及按人民币估算的价格。
- **MPEG-DASH**：大多数画质（包括纯音频）同时也以 DASH 格式提供，并录制为 MP4 文件。默认情况下 FLV 优先于 DASH：即使你偏好的画质（例如原画）仅提供 DASH，或者 `dash` 排在其他格式之后，程序仍会优先录制 FLV。如需录制 DASH，请在 TikTok 平台设置、模板或主播的 **首选格式** 中将 `dash` 放在第一位（或仅填写 `dash`），并搭配 Mesio 引擎使用（详见 [MPEG-DASH 录制](../concepts/engines.md#mpeg-dash)）。网页端内置播放器无法播放 DASH 流。

</Callout>
