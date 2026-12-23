# 其他平台

## AcFun

- **URL**：`https://live.acfun.cn/live/{房间号}`
- **协议**：FLV
- **弹幕**：❌ 不支持

## PandaTV（pandalive.co.kr） {#pandatv}

- **URL**：`https://www.pandalive.co.kr/play/{id}`
- **协议**：HLS
- **弹幕**：❌ 不支持

<Callout type="info" title="密码房与 19+ 限制房间">

- **密码房**：在主播 URL 后追加 `?pwd=...` 参数（例如 `https://www.pandalive.co.kr/play/{id}?pwd=secret`）。
- **成人 / 19+ 房间**：受年龄限制的直播默认会因 `AgeRestrictedContent` 错误检测失败，需选择一个包含有效 PandaTV 登录 Cookie 的[账号配置](../concepts/configuration.md#账号配置与选择)。

</Callout>

## Picarto

- **URL**：`https://picarto.tv/{频道}`
- **协议**：HLS/MP4
- **弹幕**：❌ 不支持

<span id="redbook" className="block scroll-mt-24" aria-hidden="true" />

## 小红书

- **URL**：`https://xhslink.com/m/{id}`、`https://xhslink.com/o/{id}`、`https://xhslink.com/a/{id}`、`https://xhslink.cn/n/{id}`、`https://www.xiaohongshu.com/livestream/{room_id}`、`https://www.rednote.com/livestream/{room_id}`
- **协议**：FLV/HLS
- **弹幕**：✅ 已支持（聊天与礼物）

<Callout type="info" title="分享链接与直播间直链">

支持 `xhslink.com` / `xhslink.cn` 分享链接，以及 `xiaohongshu.com` / `rednote.com` 直播间链接。开源版暂不支持 `xiaohongshu.com/user/profile/...` 与 `rednote.com/user/profile/...` 这类个人主页直链。

注意：分享链接与直播间直链仅对应单次直播，主播下次重新开播时请复制新的链接。

直播间无需账号即可解析。如果选择了[账号配置](../concepts/configuration.md#账号配置与选择)且其 Cookie 中未包含 `a1` 字段，系统会自动回退为匿名请求，不会再直接报错。

弹幕与礼物均无需账号即可采集。连击礼物会随连击过程逐次记录，因此一次连击可能对应多条礼物记录，`giftcount` 相加即为总数。礼物会按薯币记录[价格](../guides/danmu.md#gift-prices)，免费礼物的价格为 `0`。

</Callout>

### 批量检测（`batch_detection`）<Badge type="tip" text="Premium" />

小红书批量检测现已在面向捐赠者的 [Premium](/premium) 版本中提供，可在单次请求中同时检测多位主播，并在主播重新开播时持续追踪新的直播会话。

## Twitcasting

- **URL**：`https://twitcasting.tv/{用户}`，也支持 `c:{名称}`、`g:{数字}` 这类带前缀的用户 ID
- **协议**：HLS
- **弹幕**：✅ 已支持

公开直播无需登录账号即可录制。

<Callout type="info" title="带密码的直播">

在 Twitcasting 平台设置中填写 **直播密码**（`password`），或在主播 URL 后追加 `?password=...`（例如 `https://twitcasting.tv/{用户}?password=secret`）。URL 中的密码优先于平台设置。

</Callout>

<span id="weibo" className="block scroll-mt-24" aria-hidden="true" />

## 微博

- **URL**：`https://weibo.com/u/{uid}`、`https://weibo.com/{uid}`、`https://m.weibo.cn/u/{uid}`、`https://m.weibo.cn/profile/{uid}`、`https://weibo.com/l/wblive/p/show/{id}`
- **协议**：FLV/HLS
- **弹幕**：❌ 不支持

<Callout type="info">

用户主页链接无需账号即可监控：rust-srec 会模拟手机网页版的访客方式，以游客身份查询该用户。不支持用自定义用户名代替数字用户 ID 的链接（例如 `https://weibo.com/{name}`），请打开对方主页后复制带数字 ID 的链接。

[账号配置](../concepts/configuration.md#账号配置与选择)是可选项，仅在微博拒绝游客查询时才会启用。若此时微博提示该账号已退出登录，扫码登录的账号会自动重新登录（参见[二维码登录](#二维码登录)）；其他账号则会被标记为需要重新登录，并发送账号通知。

</Callout>

### 二维码登录

1. 进入 **设置** → **平台**，打开 **微博**。
2. 在 **网络** 标签页点击 **添加账号**，填写名称，保持选中 **扫码登录** 并点击 **显示二维码**（已有账号需要重新登录时，可点击该行的 **重新登录**，或在 **…** 菜单中选择 **扫码登录**）。
3. 使用微博 App 扫码并确认登录。
4. 登录完成后账号配置会自动保存；要使用它，请点击账号列表上方的 **更改**，在 **账号选择** 中选中它并保存页面。

微博账号是可选的，账号异常绝不会中断监控或录制：只要账号不可用，微博主播就会自动改为以未登录状态检测。账号配置中显示的是本次登录获取的 `weibo.com` Cookie，其余登录信息保存在 **刷新令牌** 中，无需手动修改。微博账号会在每天首次使用时，以及你在账号的 **…** 菜单中选择 **校验** 时向微博核验一次。如果每日检查被微博拦截，账号不会被标记为无效，仍会照常使用。

扫码登录的账号支持自动续期：当微博将其登出时，rust-srec 会像浏览器一样使用已保存的登录信息自动重新登录，无需再次扫码即可继续使用。如果续期失败，该账号会暂时跳过检测，并发送 **凭据刷新失败** 通知，最早在一小时后重试续期。如果微博要求重新登录，通知中会明确说明；在你点击 **重新登录** 前，录制会在不使用该账号的情况下继续进行。由于每次续期都会替换已保存的登录信息，如果你在另一个 rust-srec 实例中使用了同一份账号配置副本（例如从备份恢复），其中任一实例续期后，另一份副本就可能无法再续期；请为每个实例分别扫码登录。

从已登录 `weibo.com` 的浏览器粘贴的 Cookie 同样会接受检查，但不会自动续期。如果 `weibo.com` 判定这些 Cookie 未登录，该账号会被标记为无效，并发送 **凭据无效** 通知；在你点击 **重新登录** 前，录制会在不使用该账号的情况下继续进行。如果 `weibo.com` 返回的页面中不含当前账号信息，**校验** 会提示无法检查该账号。

### 批量检测（`batch_detection`）<Badge type="tip" text="Premium" />

微博批量检测现已在面向捐赠者的 [Premium](/premium) 版本中提供，用于降低多主播场景下的检测开销。

<LegacySection id="熊猫直播">

此节内容已移至 [PandaTV（pandalive.co.kr）](#pandatv)。

</LegacySection>
