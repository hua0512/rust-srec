# 抖音

[抖音](https://www.douyin.com)是中国的短视频和直播平台。

## URL 格式

```
https://live.douyin.com/{房间号}
```

## 功能

- ✅ FLV 和 HLS 流
- ✅ 弹幕采集（聊天；登录账号后还可采集礼物）
- ✅ 多画质选项
- ✅ 可选择 PC 或移动端 API
- ✅ 互动玩法（互动直播）检测
- ✅ 仅 App 观看的电台与语音直播间

## 认证

抖音通常无需账号即可正常录制：未提供 `ttwid` Cookie 时会自动获取。你可以通过 `ttwid_management_mode` 控制自动获取 `ttwid` 的方式：

- `global`（默认）：在所有抖音提取器间共享同一个自动获取的 `ttwid`。
- `per_extractor`：为每个提取器实例单独获取一份 `ttwid`。

如需使用已登录会话或自己的 `ttwid`，请在 **设置** → **平台** → **抖音** 的 **网络** 标签页中把这些 Cookie 添加为[账号配置](../concepts/configuration.md#账号配置与选择)，并选中该账号。

## 礼物 {#gifts}

抖音只向已登录的观众推送礼物消息。要录制礼物，请选用一个账号配置，其 Cookie 需来自已登录的 `live.douyin.com`，并包含 `sessionid`。未登录时只能录到聊天弹幕，不会有礼物。

- **获取 Cookie**：在浏览器开发者工具的“网络”面板中，复制请求标头里的 `cookie`。控制台中的 `document.cookie` 不包含登录 Cookie。
- **账号限制**：同一账号同时观看过多直播间时，抖音可能停止向它推送礼物，但聊天弹幕仍然正常。如果礼物缺失，可以把主播分配给多个账号。
- **数量**：连击礼物会随连击过程逐次记录，因此一次连击可能对应多条礼物记录。每条的 `giftcount` 只包含新增的数量，相加即为总数。
- **价格**：弹幕 XML 中的 `price` 是单个礼物的价格，单位为千分之一元，与哔哩哔哩礼物一致；乘以 `giftcount` 即为总价。价格按抖音 1 元 = 10 抖币换算，因此 1 抖币的礼物价格为 `100`。

## 批量检测<Badge type="tip" text="Premium" />

抖音批量检测现已在面向捐赠者的 [Premium](/premium) 版本中提供，用于提升多主播场景下的开播监测效率。

<Callout type="warning">

- **画质选择**：可在配置中开启 `force_origin_quality` 以强制获取最高画质（实验性功能：如果所请求的画质不可用，可能导致无法获取视频流）。
- **地区限制**：部分直播有地区限制，可能需要中国大陆的代理（见[代理](../concepts/configuration.md#proxies)）或 VPN。

</Callout>

<Callout type="info">

- **流格式选择**：强烈建议优先录制 **FLV** 格式，以获得更好的稳定性。
- **双画面**：默认支持双画面数据采集。
- **互动玩法**：默认将“互动玩法”直播间视为未开播（`skip_interactive_games`）；关闭该选项即可录制。
- **移动端 API**：如果 PC 端接口失效，可以尝试开启 `force_mobile_api`。

</Callout>
