# Douyin

[Douyin](https://www.douyin.com) (抖音) is a Chinese short video and live streaming platform.

## URL Format

```
https://live.douyin.com/{room_id}
```

## Features

- ✅ FLV and HLS streams
- ✅ Danmaku collection (chat, plus gifts with a signed-in account)
- ✅ Multiple quality options
- ✅ Choice between PC and Mobile API
- ✅ Interactive game stream detection
- ✅ App-only radio and audio rooms

## Authentication

Douyin usually records without an account: when no `ttwid` cookie is supplied, one is obtained automatically. Control how automatically fetched `ttwid` cookies are managed with `ttwid_management_mode`:

- `global` *(default)*: shares one automatically obtained `ttwid` across Douyin extractors.
- `per_extractor`: fetches an independent `ttwid` per extractor instance.

To use a logged-in session or your own `ttwid`, add its cookies as an [account profile](../concepts/configuration.md#account-profiles-and-selection) in **Settings** → **Platforms** → **Douyin**, on the **Network** tab, and select it.

## Gifts

Douyin sends gift messages only to signed-in viewers. To record gifts, select an account profile whose cookies come from a signed-in `live.douyin.com` session, including `sessionid`. Without one, chat is recorded and gifts are missing.

By default the account's cookies are used only for danmu collection. Status checks, stream extraction and recording stay anonymous, so the account is not marked as watching the room. Without an account, a guest `ttwid` is used automatically.

Some private or login-required rooms need the account during extraction and recording. Turn on **Use Account Cookies for Recording** (`use_account_cookies`) under **Settings** → **Platforms** → **Douyin** → **Security & Identity**. The account may then appear in the room's viewer list.

- **Cookies**: Copy the `cookie` request header from the **Network** tab of your browser's developer tools. `document.cookie` in the console leaves out the login cookies.
- **Limits**: Douyin may stop sending gifts to an account that watches many rooms at once, while chat keeps arriving. Spread busy channels over several accounts if gifts go missing.
- **Counts**: A combo is recorded as it grows, so one combo can appear as several gifts. Each `giftcount` is only what was added since the last entry; add them up for the total.
- **Prices**: Each gift is saved with its price in diamonds (抖币) and in yuan. See [Gift prices](../guides/danmu.md#gift-prices).

## Batch Detection<Badge type="tip" text="Premium" />

Douyin batch detection is available in the [Premium](/premium) edition for project supporters, improving multi-channel monitoring efficiency.

<Callout type="warning">

- **Stream Quality**: Use `force_origin_quality` in configuration to attempt to force the highest available quality. (Experimental: may result in no video streams if the requested quality is unavailable).
- **Region Restriction**: Some streams are region-restricted and may require a proxy in mainland China (see [Proxies](../concepts/configuration.md#proxies)) or a VPN.

</Callout>

<Callout type="info">

- **Stream Format**: Strongly recommended to prefer **FLV** for better stability.
- **Double Screen**: Support for double screen stream data is enabled by default.
- **Interactive Games**: "Interactive Games" (互动玩法) rooms are treated as offline by default (`skip_interactive_games`); turn the option off to record them.
- **Mobile API**: If the PC API fails, try enabling `force_mobile_api`.

</Callout>
