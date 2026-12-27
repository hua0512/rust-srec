# platforms-parser AGENTS.md

Applies to `crates/platforms`, package `platforms-parser`: the platform extractors and chat clients. The [library crate rules](../AGENTS.md) apply too.

- Tests that hit live platforms are `#[ignore]`d; keep new ones that way.
- Protocol facts live beside the code: chat and gifts in each platform's `danmu.rs` and its message types, playback in its builder. Read them before changing a client, and record new findings there, not here.
- Gift combos: platforms leave messages out, repeat them and send them out of order. Count the growth of a combo's running total through `DanmuHistory` (`danmaku/history.rs`), never by adding up messages or waiting for an end message.
- TikTok's `cmaf` stream is a live DASH MPD and is opt-in (`format_opt_in`); FLV stays the default.
- `proto/douyin.proto` and `proto/tiktok.proto` declare only the fields the danmu clients use. Sync Douyin's with [`scripts/sync-douyin-proto.mjs`](../../CONTRIBUTING.md#common-commands-repo-root), and do not commit the `--full` output.
- Douyu: `live_signed_in_playback` (ignored; set `DOUYU_COOKIES` and `DOUYU_LIVE_URL`) checks App and Web playback against a real account.

## Adding a platform

Adding a platform touches, besides its directory: `extractor/platforms.rs`, the registry in `extractor/factory.rs` (the entry holds the name, home page and URL patterns that `strev platforms` and the backend's proxy check read; a batch status probe, if any, attaches with `; batch: PROBE`), `extractor/platform_configs.rs` if it has settings, `danmaku/registry.rs` if it has chat, `crates/platforms/README.md`, `strev-cli/README.md`, a backend migration seeding its `platform_config` row (e.g. `rust-srec/migrations/20260715000000_add_soop_platform.sql`), frontend `src/components/pipeline/constants.tsx` (icon and colours), `src/lib/platform.ts` if the brand is not the capitalized name, `src/lib/url.ts` if its images need a referer, and `src/api/schemas/platform-configs.ts` if it has settings, the docs pages under `rust-srec/docs/{en,zh}/platforms/`, and the platform lists in the root `README.md`/`README.zh-CN.md`.
