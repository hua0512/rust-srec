# Huya

[Huya](https://www.huya.com) (虎牙) is a Chinese game streaming platform.

## URL Format

```
https://www.huya.com/{room_id}
```

## Features

- ✅ FLV and HLS streams
- ✅ Danmaku collection (chat and gifts)
- ✅ Multiple quality options
- ✅ Automatic CDN selection

## Batch Detection<Badge type="tip" text="Premium" />

Huya batch detection is available in the [Premium](/premium) edition for project supporters, improving multi-channel monitoring efficiency.

<Callout type="info">

- **Authentication**: Typically **not required**. If specific streams need cookies, add them as an account profile in **Settings** → **Platforms** → **Huya**.
- **Preferred Format**: Huya supports both **FLV** and **HLS**. FLV is generally recommended for recording.
- **Stream Quality**: Turn on **Force Origin Quality** (`force_origin_quality`, off by default) to attempt to get the highest available quality.
- **Extraction API Mode** (`api_mode`): `WEB` (default) reads the room page; `MP` and `WUP` use Huya's app APIs and work only for rooms with numeric IDs. Rooms with non-numeric IDs always use `WEB`.
- **Client Type (ctype)** (`platform`): the client identity sent with stream requests, `huya_pc_exe` by default.
- **CDN Selection**: The extractor automatically attempts to select the best CDN for your location.
- **Danmaku**: Chat and gifts are recorded without an account. A gift combo is recorded as it grows, so one combo can appear as several gifts; add up their `giftcount` for the total. Gifts are saved with the [price](../guides/danmu.md#gift-prices) that Huya reports in 虎牙币; free ones have none. Some gifts, such as 上上签, draw another gift. Huya reports a price for both, so **Top Gifters** adds up both. Purchases of noble titles (贵族) and guard memberships (守护) are not recorded.

</Callout>
