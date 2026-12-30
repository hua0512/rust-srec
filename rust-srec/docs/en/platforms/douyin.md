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

Douyin usually records without an account: when the selected account has no `ttwid` cookie, one is obtained automatically. Control how automatically fetched `ttwid` cookies are managed with `ttwid_management_mode`:

- `global` *(default)*: shares one automatically obtained `ttwid` across Douyin extractors.
- `per_extractor`: fetches an independent `ttwid` per extractor instance.

Add an [account profile](../concepts/configuration.md#account-profiles-and-selection) under **Settings → Platforms → Douyin → Network** and select it. By default, Douyin can use the selected account for live checks and extraction, recording and playback, and chat.

To limit account cookies to chat, set **Use the account for** to **Chat only** under **Account selection**. Set this on the platform for all Douyin streamers. For a smaller group or a single streamer, change usage in the template's Douyin override or the streamer's settings and leave the account on **Inherit**.

If the account's cookies include a `ttwid`, live checks use it even when **Live checks** is off. It identifies the browser rather than the login, and no other account cookie is sent with it, but Douyin may still be able to link these requests to the account. To avoid that, leave `ttwid` out of the account's cookies.

A room that the streamer opened only to some viewers shows **Access restricted** on the streamer card instead of *Offline*, with what to do about it. To record it, use an account that is allowed to watch: choose **Everything**, or choose **Custom** and turn on **Live checks**. If media requests also require a login, turn on **Recording and playback** too. Signed-in room requests may make the account appear in the viewer list.

## Gifts

Douyin sends gift messages only to signed-in viewers. To record gifts, allow chat collection to use an account with cookies from a signed-in `live.douyin.com` session, including `sessionid`. Signed-out chat still includes messages but omits gifts.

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
