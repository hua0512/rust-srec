# Library crates AGENTS.md

These notes apply to the library crates under `crates/`. Package names differ from directory names in three places: `crates/mesio` is `mesio-engine`, `crates/platforms` is `platforms-parser`, and the `mesio` package is the CLI in `mesio-cli/`.

Dependencies point one way, from extraction and engine crates down through processing, containers and codecs to primitives. `clouddrive2` depends on no other workspace crate. For a change to a shared contract, use the Cargo manifests to find the consumers that need validation, including the backend crates in `rust-srec/crates/`.

## mesio-engine (`crates/mesio`)

For changes to scheduling, storage or assembly, consult [the segment engine design](mesio/docs/HLS_ENGINE_ARCHITECTURE.md). The [README](mesio/README.md) has the session contract (guaranteed `items`, best-effort `events`).

- `MesioDownloader` is the only way to start a download. Give each public item one path, and keep test-only helpers behind `#[cfg(test)]`.
- `segment_engine/` is protocol-neutral and shared by HLS and DASH. `dash/manifest/` is pure MPD parsing and resolution with no I/O.

Keep these design decisions unless the agreed scope changes them. Clarify a proposed reversal only when the decision is still open.
- No ffmpeg dependency for muxing or decryption and no third-party MP4/MPD crate: extend `crates/mp4`, citing the spec clause, fuzzed, never panicking.
- DRM (CENC) uses native ISO/IEC 23001-7 decryption in `crates/mp4` (`cenc`, `cbc1`, `cens`, `cbcs` for MPEG-DASH and HLS fMP4) with caller-supplied keys or a `KeyProvider`; without a configured provider, protected streams fail with `DownloadError::Unsupported`. Built-in CDM license acquisition and MPEG-TS `SAMPLE-AES` remain out of scope.
- Known limits kept on purpose: HLS progress counts bytes from failed attempts (real network traffic); `DownloadError::StreamNetwork` keeps a string reason because rust-srec constructs it; the opt-in `vod_segment_timeout` only arms once a later segment has arrived; one slow VOD segment can hold the 80% byte window (skipping instead used to drop segments still in flight); a DASH encoder restart that reuses segment numbers ends through the 60 s stall watchdog; a video-only DASH Period waits up to `max_audio_lag` and reports `TrackStalled` (see `dash/mux.rs`).

## platforms-parser (`crates/platforms`)

- Tests that hit live platforms are `#[ignore]`d; keep new ones that way.
- TikTok's `cmaf` stream is a live DASH MPD and is opt-in (`format_opt_in`); FLV stays the default.
- Douyin: `proto/douyin.proto` declares only the fields the danmu client reads. Sync it with [`scripts/sync-douyin-proto.mjs`](../CONTRIBUTING.md#common-commands-repo-root), and do not commit the `--full` output. Gifts arrive only on signed-in connections. Count them by the growth of `repeat_count` per `group_id`: Douyin leaves out many `repeat_end` messages, and sends some twice.
- TikTok: `proto/tiktok.proto` declares only the fields the danmu client uses. Gifts reach guests and are counted like Douyin's, but `group_id` is a clock time in milliseconds, so a combo is identified by sender and `group_id`. Large animated gifts (`type` 2) are marked as combos but never get a `repeat_end`. Totals can arrive out of order. After a reconnect TikTok sends the last few chat messages again, and some gifts.
- Douyu gifts reach guests, as `dgb` for one recipient or `bdgb` for several (`rlist`), never as both. Combos have no ID: they are told apart by sender, gift, batch size and recipient, because everyone on the seats of a voice room can get gifts. `hits` (`bcnt` × `gfcnt`) is the running total, starts again with each combo, and skips values because Douyu leaves messages out for everyone, so count its growth instead of adding up `gfcnt`. `audiosocial_all_seats_gift` repeats gifts that also arrive as `dgb`. A non-zero `pid` marks an item from the sender's backpack, which may be free although the item lookup gives it a price; only gifts without one get a price. Not recorded: noble titles (`anbc`, `rnewbc`) and diamond fan memberships (`dfobc`, `dfrbc`), which also announce purchases made in other rooms.
- Huya chat and gifts (URI 6501) reach guests in the groups `live:{uid}` and `chat:{uid}`, one message per frame (command 7) or several (command 22). Sender, `iItemType` and `lComboSeqId` identify a combo, as on Huya's website, and `iItemCount` × `iItemGroup` is its running total, which skips steps and can arrive out of order, so count its growth. `lPayTotal` is what this one message cost in hundredths of a 虎牙币, which Huya sells at 1 yuan; 虎粮 can change from free to paid within a combo. A gift drawn from another one, such as a 圣诞荧光棒 from a 圣诞铃铛, comes as a gift of its own whose `lPayTotal` is its list price. Huya's extension API reports `lPayTotal` as the amount paid (`totalPay`) for every gift, so the client prices drawn ones too. Chat follows Huya's player: `iShowMode` 0 and 2 (`BulletScreenOnly`) are danmu, while 1 (`PubScreenOnly`, chat panel) and `lUid` -1 are skipped. Not recorded: noble titles and guard memberships.
- Douyu: the App endpoint gets origin quality only with the `token` built from the account's `acf_*` cookies (`app_token()` in `douyu/app.rs`). Signed-in Web needs the session cookies on `getEncryption` too, or signing returns 403. Wangsu URLs carrying a single non-zero `expire` (such as signed-out Web `expire=300`) keep the original parameter intact, append `&expire=0`, and record the unmodified URL in `StreamInfo::fallback_urls` so engines can fail over generically. `live_signed_in_playback` (ignored; set `DOUYU_COOKIES` and `DOUYU_LIVE_URL`) checks both paths against a real account.
- RedBook: chat connects as an anonymous Web guest to the PC Web RWP JSON WebSocket (`wss://apppush-rws.xiaohongshu.com/rwp`) via rate-limited `login/activate` (`WebGuestActivate`) -> `web/v1/celestial/lt` (`WebCelestialLt`, requires `c_device_id`, `X-s` and `X-t`; omitting `c_device_id` returns 503), keyed by `ProxyTarget`. Active connections check out exclusive guest sessions from a per-route idle pool (never sharing a `uid` concurrently across rooms, avoiding `2000007` socket limits) and return unpoisoned guests on disconnect so reconnects reuse `web_session` and refresh `a_lt` at half-life (`expired_time / 2`) without re-activating. `LOGIN` (`t=2, s=0`) pre-registers `bizInfos: [{bizName: "room", serializeType: "json"}]`, `JOIN_ROOM` (`t=2, s=8`) joins the live room (ACK `9001` or push `s=11` `DISMISS_ROOM` closes the stream), and transport `PING` (`{"v":1,"t":0}`) answers immediately and triggers the Base64-encoded `liveHeartBeat` (`t=3`) frame once joined; `2000022`/`2000023` throttle ACKs pause business heartbeats for 60 s..300 s. Gifts arrive on both `gift_dock_and_effect` (real-time per hit, may arrive out of order, and is the only event for first-time fans badges) and `gift_comment` (combo settlement); `gift_settle` is deprecated. Deduplicate across both via the monotonic high-water mark of `comb_count` per `comb_key` in `DanmuHistory`, and always read unit prices from `base_gift_info.coins` because free (`type=2, coins=0`) and paid (`type=0, coins=1`) gifts can share a display name under different IDs.

Adding a platform touches, besides its directory: `extractor/platforms.rs`, the registry in `extractor/factory.rs` (the entry holds the name, home page and URL patterns that `strev platforms` and the backend's proxy check read; a batch status probe, if any, attaches with `; batch: PROBE`), `extractor/platform_configs.rs` if it has settings, `danmaku/registry.rs` if it has chat, `crates/platforms/README.md`, `strev-cli/README.md`, a backend migration seeding its `platform_config` row (e.g. `rust-srec/migrations/20260715000000_add_soop_platform.sql`), frontend `src/components/pipeline/constants.tsx` (icon and colours), `src/lib/platform.ts` if the brand is not the capitalized name, `src/lib/url.ts` if its images need a referer, and `src/api/schemas/platform-configs.ts` if it has settings, the docs pages under `rust-srec/docs/{en,zh}/platforms/`, and the platform lists in the root `README.md`/`README.zh-CN.md`.

## clouddrive2 (`crates/clouddrive2`)

- Speaks CloudDrive2's gRPC API as gRPC-Web over the caller's HTTP/1.1 `reqwest::Client`, with `prost` messages; no `tonic`. It knows nothing about rust-srec.
- `proto/clouddrive.proto` is a trimmed copy of the official schema (source and version in its header). Copy message blocks verbatim from the official file, except `CloudDriveFile`, which keeps a trimmed set of fields. Then [regenerate](../CONTRIBUTING.md#common-commands-repo-root) the tracked `src/proto/clouddrive.rs`.
- `fake.rs` is the scripted fake server, public behind the `fake-server` feature for other crates' tests. Extend it rather than writing another fake.
- Never log, format or return the API token; `Client`'s `Debug` redacts it.

## Codec headers

- `aac`, `av1`, `h264`, `h265` and `h266` each read the complete headers of one codec. What they share is in `bytes-util` (bit and byte readers, the bit writer, `Error` and `Partial`), `expgolomb` and `h26x` (NAL units, `hvcC`/`vvcC` arrays, cropping, and the VUI syntax that H.264 and H.265 have in common). `codecs` only picks the parser for a configuration record.
- Container crates call these instead of parsing codec headers themselves. Use `parse_partial` when the picture size, profile or colours are enough: some encoders write parameter sets that are damaged after them.
- `h266::Sps` ends with the conformance window, because the colours follow all of the coding tool syntax. AV1 in MPEG-TS is not read, because its AOMedia specification is still a draft.
- Compare parser changes with FFmpeg's `trace_headers` bitstream filter, and with the conformance streams that ITU-T publishes for each video codec. `h264::Sps::write` has to return the bits of every SPS that was parsed.

## Processing crates

- `flv`: `FlvEncoder` (`writer_async.rs`) has no in-repo callers yet. It is kept for sending live FLV over the network, where the seeking `FlvWriter` cannot be used.
- `flv-fix`: the operator order in `FlvPipeline::build_pipeline` (`pipeline.rs`) is significant.

## Testing

Focus on malformed input for binary and wire formats, signing, redaction and auth helpers, stream-repair ordering, segment-engine state transitions, cancellation, backpressure and fault injection. Keep project contracts such as secret redaction in custom `Debug` output and compatibility with older wire formats.
