# Other Platforms

## AcFun

- **URL**: `https://live.acfun.cn/live/{room_id}`
- **Protocol**: FLV
- **Danmaku**: ❌ Not supported

## PandaTV

- **URL**: `https://www.pandalive.co.kr/play/{id}`
- **Protocol**: HLS
- **Danmaku**: ❌ Not supported

<Callout type="info" title="Password &amp; adult rooms">

- **Password-protected rooms**: Append `?pwd=...` to the streamer URL (for example `https://www.pandalive.co.kr/play/{id}?pwd=secret`).
- **Adult / 19+ rooms**: Age-restricted broadcasts fail with `AgeRestrictedContent` unless you select a logged-in [account profile](../concepts/configuration.md#account-profiles-and-selection) with valid PandaTV cookies.

</Callout>

## Picarto

- **URL**: `https://picarto.tv/{channel}`
- **Protocol**: HLS/MP4
- **Danmaku**: ❌ Not supported

<span id="redbook" className="block scroll-mt-24" aria-hidden="true" />

## Redbook (小红书)

- **URL**: `https://xhslink.com/m/{id}`, `https://xhslink.com/o/{id}`, `https://xhslink.com/a/{id}`, `https://xhslink.cn/n/{id}`, `https://www.xiaohongshu.com/livestream/{room_id}`, `https://www.rednote.com/livestream/{room_id}`
- **Protocol**: FLV/HLS
- **Danmaku**: ✅ Supported (chat and gifts)

<Callout type="info" title="Share links and direct room links">

Use `xhslink.com` / `xhslink.cn` share links or `xiaohongshu.com` / `rednote.com` livestream links. Direct profile URLs such as `xiaohongshu.com/user/profile/...` and `rednote.com/user/profile/...` are not supported in the open-source edition.

Note: share links and direct room links point to a single broadcast. Copy a fresh link when the streamer starts a new broadcast.

Live rooms work without an account. If you select an [account profile](../concepts/configuration.md#account-profiles-and-selection), cookies without an `a1` value automatically fall back to anonymous requests.

Chat and gifts are recorded without an account. A gift combo is recorded as it grows, so one combo can appear as several gifts; add up their `giftcount` for the total. Gifts are saved with their [price](../guides/danmu.md#gift-prices) in Redbook coins (薯币), with free gifts recorded at `0`.

</Callout>

### Batch Detection (`batch_detection`)<Badge type="tip" text="Premium" />

Redbook batch detection is available in the [Premium](/premium) edition for project supporters, letting you check multiple hosts in one request and follow new broadcasts across sessions.

## Twitcasting

- **URL**: `https://twitcasting.tv/{user}`, including prefixed user IDs such as `c:{name}` and `g:{number}`
- **Protocol**: HLS
- **Danmaku**: ✅ Supported

Public broadcasts record without an account.

<Callout type="info" title="Password-protected broadcasts">

Set **Stream Password** (`password`) in the Twitcasting platform settings, or add the password to the streamer URL as `?password=...` (for example `https://twitcasting.tv/{user}?password=secret`). A password in the URL takes priority.

</Callout>

## Weibo

- **URL**: `https://weibo.com/u/{uid}`, `https://weibo.com/{uid}`, `https://m.weibo.cn/u/{uid}`, `https://m.weibo.cn/profile/{uid}`, `https://weibo.com/l/wblive/p/show/{id}`
- **Protocol**: FLV/HLS
- **Danmaku**: ❌ Not supported
<Callout type="info">

User links work without an account: rust-srec looks the user up as a guest, the way the mobile site does for a visitor. Links with a custom name in place of the numeric user ID, such as `https://weibo.com/{name}`, are not supported; open the profile and copy the link with the number.

An [account profile](../concepts/configuration.md#account-profiles-and-selection) is optional. It is used only when Weibo does not accept the guest lookup. If Weibo then reports that the account is signed out, an account signed in by QR code signs itself in again (see [QR code login](#qr-code-login)); any other account is marked as needing a new login and you get the account notification.

</Callout>

### QR code login

1. Go to **Settings** → **Platforms** and open **Weibo**
2. In the **Network** tab, click **Add account**, enter a label, keep **Scan QR code** selected and click **Show QR code** (to sign an existing account in again, use **Log in again** on its row or **Log in with QR code** in its **…** menu)
3. Scan the QR code with the Weibo app and confirm the login
4. The profile is saved when the login completes; to use it, click **Change** above the account list, select it under **Account selection** and save the page

The account is optional, and a problem with it never stops monitoring or recording: whenever it cannot be used, Weibo streamers are checked without an account. The profile shows the login's weibo.com cookies; the rest of the login is kept with it in **Refresh token**, which you can leave as it is. Weibo accounts are checked with Weibo on their first use each day and when you choose **Validate** in the account's **…** menu. If Weibo blocks the daily check, the account is not marked invalid and is used as it is.

An account signed in by QR code renews itself: when Weibo signs it out, rust-srec signs it in again from the saved login, as a browser does, and the account keeps working without a new scan. If the renewal fails, the account is left out of checks for now, you get the **Credential refresh failed** notification, and the renewal is tried again an hour later at the earliest. If Weibo asks for a new login instead, the notification says so; recording goes on without the account until you use **Log in again**. Every renewal replaces the saved login, so a copy of the profile in another rust-srec install, for example one restored from a backup, may stop renewing once either copy has renewed; sign each install in with its own QR scan.

Cookies pasted from a browser signed in to weibo.com are checked too, but they are not renewed. If weibo.com treats them as signed out, the account is marked invalid and you get the **Credential invalid** notification; recording goes on without it until you use **Log in again**. If weibo.com shows a page without the account, **Validate** reports that the account cannot be checked.

### Batch Detection (`batch_detection`)<Badge type="tip" text="Premium" />

Weibo batch detection is available in the [Premium](/premium) edition for project supporters, reducing polling overhead across multiple channels.
