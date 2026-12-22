# Twitch

[Twitch](https://www.twitch.tv) 是提供游戏等内容的直播平台。

## URL 格式

```
https://www.twitch.tv/{频道名}
```

## 功能

- ✅ HLS 流
- ✅ 弹幕采集（通过 IRC WebSocket）
- ✅ 多画质选项
- ✅ 支持订阅者专属直播（需要 OAuth）

<Callout type="info">

- **认证说明**：大多数直播均为公开内容，无需认证。对于 **订阅者专属** 直播，请在 **设置** → **平台** → **Twitch** 的 **网络** 标签页中添加一个 Twitch 账号配置，并将你的 OAuth 令牌填写为访问令牌。
- **OAuth 令牌**：在 `twitch.tv` 登录后，复制浏览器 Cookie 中 `auth-token` 的值。你可以将其直接填为账号配置的访问令牌，也可以将完整的 `auth-token=…` Cookie 放入账号配置的 Cookie 中；带有 `oauth:` 前缀同样可接受，程序会自动忽略该前缀。该令牌不会自行过期，只有在对应浏览器会话中退出登录或修改密码后才会失效。
- **账号检查**：Twitch 账号会在每天首次使用时，以及你在账号的 **…** 菜单中选择 **校验** 时向 Twitch 核验一次。如果令牌被 Twitch 拒绝，该账号会被标记为无效，账号池中的录制会自动切换到下一个账号。重新登录并替换令牌即可恢复；Twitch 令牌不支持自动刷新。
- **H.265 与 AV1**：部分频道的最高画质仅以 H.265 或 AV1 编码提供。只有在 Twitch 平台设置中开启 **允许 H.265 (HEVC)** 或 **允许 AV1** 后，Twitch 才会返回这些画质；默认情况下仅列出 H.264 画质，且较低画质无论是否开启都可能仍为 H.264。请仅在你的播放器和后处理流程均支持这些编码时开启。这两项设置仅对内置提取器生效，不影响 Streamlink。
- **批量检测**：在平台的 **特定** 标签页中开启 **批量检测**，即可在单次请求中检查最多 100 个未开播频道；具体行为与注意事项详见[批量检测](./index.md#batch-detection)。
- **Streamlink 提取器**：当 Twitch 主播的提取器设为 Streamlink 时，所选账号配置的访问令牌会作为 API 授权请求头传给 Streamlink 的 Twitch 插件，账号配置中的 Cookie 也会一并传入。
- **弹幕采集**：可采集聊天消息和 Bits 打赏。打赏时附带的消息会记录为聊天，Bits 则另外记录为一条名为 `Bits` 的礼物，`giftcount` 即打赏数量。参见[礼物价格](../guides/danmu.md#gift-prices)。
- **代理建议**：如果遇到卡顿或地区限制，建议使用代理（参见[代理](../concepts/configuration.md#proxies)）。

</Callout>
