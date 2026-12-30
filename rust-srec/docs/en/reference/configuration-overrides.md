# Configuration overrides

Reference for API clients and advanced configuration. Start with [Configuration layers](../concepts/configuration.md) for examples of inheritance.

## Where each setting is configured {#where-each-setting-is-configured}

Not every field is available at every layer. The list below reflects what the resolver and
builder actually read.

- Global-only (base defaults + runtime settings): `auto_thumbnail`, concurrency/job limits,
  log filter directives
- Platform-only: `platform_specific_config`
- Template-only: `platform_overrides`, `engines_override`
- Streamer-only: `streamer_specific_config` (JSON object; see below)

<Callout type="tip" title="Column names differ between layers">

Platform and template store `stream_selection_config` (JSON), which becomes
`MergedConfig.stream_selection`; streamer overrides use the same key `stream_selection_config`.
The global layer names its engine and extractor defaults `default_download_engine` and
`default_extractor`, while platform, template and streamer use `download_engine` and
`extractor`.

</Callout>

## Merge rules (important details) {#merge-rules-important-details}

The builder is intentionally conservative: most fields are "override if present".

### Scalars: higher layer overrides {#scalars-higher-layer-overrides}

For most string/number/bool fields, a higher layer replaces the value when it provides one.

### Monitoring intervals: streamer check and offline detection {#monitoring-intervals}

`streamer_check_delay_ms` controls the routine live-check interval for offline streamers. It resolves across all four layers (global, platform, template and streamer): leaving it empty (`null`) on a higher layer inherits the layer below, and the batch-detection cache window follows each streamer's resolved interval. For Bigo with healthy live notifications, push satisfies routine offline polls between configurable batch safety checks (`notification_safety_check_secs`, 10 minutes by default), while `streamer_check_delay_ms` governs fallback batch polling whenever notifications fail as well as streamers with **Batch Detection** turned off. Platform, template and streamer overrides enforce a minimum of `1000` ms (1 second), global values below `100` ms are raised to `100` ms, and check delays across all layers are capped at `2592000000` ms (30 days).

### Offline detection and download failure recovery share one count {#offline-detection-and-download-failure-recovery-share-one-count}

`offline_check_count` is the single inherited tolerance for consecutive offline signals. The
runtime uses the resolved per-streamer value for both:

- consecutive offline signals before confirming that a streamer has gone offline and ending its
  recording session
- consecutive download failures before placing the streamer into temporary cooldown

A recording that ends cleanly because the stream stopped counts as the first offline signal; the
rest come from offline checks `offline_check_delay_ms` apart. With the defaults
(`3` and 10 seconds) the session ends at the second offline check, about 20 seconds
after the recording stopped, and a count of `1` or `2` ends it at the first check. A recording that stops with a
network or download error does not count, so all `offline_check_count` checks are needed. If the
streamer is live again before offline is confirmed, recording continues in the same session. When
the stream itself marks its end, with an HLS end-of-playlist tag or the end of a DASH
presentation, the session ends right away.

The default is `3`. Download failures apply a minimum threshold of `2`, even when
`offline_check_count` is set to `1`, to avoid entering cooldown after one transient CDN or
network failure. Once the threshold is reached, cooldown starts at 60 seconds and doubles after
each additional consecutive failure, up to one hour. A successful status check or sustained
download progress clears the accumulated failure state.

`offline_check_delay_ms` controls the interval between offline confirmation checks and the
related session hysteresis window. It does not control the cooldown duration.

Neither value can resolve below its floor: `offline_check_count` ends up at least `1` and
`offline_check_delay_ms` at least `1000`. The clamps run on the platform, template and streamer
layers and once more when the merged config is built, so a below-floor global value is corrected
before anything reads it.

<Callout type="warning" title="Deprecated compatibility formats">

The serialized `StreamerMetadata` aliases `effective_offline_check_count` and
`effective_offline_check_delay_ms` are deprecated and will be removed in a future version. New
integrations must use `offline_check_count` and `offline_check_delay_ms`.

</Callout>

### Cookies are not a configuration field {#cookies-present-wins-including-empty-strings}

Cookies belong to account profiles, not to platform, template or streamer configuration. Which
account a scope uses is set by its [credential selection](#credential-selection-json).

The former `cookies` field of the platform and template configuration is no longer read. A request
that still sets it fails with HTTP 422 `COOKIES_REPLACED`, so a client cannot lose an account
silently; `null` or an empty string is accepted and ignored. Add the account as a profile under
`/api/credentials` and select it instead.

### Stream selection: merged by `StreamSelectionConfig::merge` {#stream-selection-merged-by-streamselectionconfig-merge}

Stream selection is merged with special semantics:

- `preferred_formats`: overrides only if `Some(non_empty_vec)`
- `preferred_media_formats`, `preferred_qualities`, `preferred_cdns`: override only if non-empty
- `min_bitrate`, `max_bitrate`: override only if non-zero
- `blacklisted_cdns`: unioned instead of replaced, so a higher layer can only add exclusions

An entry in `preferred_cdns` or `blacklisted_cdns` matches any part of the CDN name that the platform gives, or of the host name of the stream URL when it gives none. A blacklisted entry is also checked against the host name of every backup URL. The path and query of a URL never match.

`blacklisted_cdns` has no fallback: when every stream is on a blacklisted CDN, the streamer counts as offline and nothing is recorded. `preferred_cdns` only changes the order in which streams are tried.

This allows a template to specify only the parts it cares about without losing platform defaults.

### Pipelines: higher layer replaces the whole pipeline {#pipelines-higher-layer-replaces-the-whole-pipeline}

Pipelines are parsed from JSON into a `DagPipelineDefinition`. When a layer provides a pipeline,
it replaces the previous pipeline definition as a whole (there is no step-by-step merge).

A template can also carry pipelines inside `platform_overrides[platform_name]`. Those are more
specific than the template's own top-level `pipeline`, `session_complete_pipeline` and
`paired_segment_pipeline` fields, so the resolver applies them after the template layer and they
win over it.

See:

- [Post-processing guide](../concepts/pipeline.md)

### Platform extras: shallow JSON merge, `null` does not override {#platform-extras-shallow-json-merge-null-does-not-override}

Platform extractor options are carried via `platform_extras` (a JSON blob) and merged with a
shallow object merge:

- If both sides are JSON objects, keys from the higher layer overwrite keys from the lower layer.
- `null` values in the higher layer are ignored (they do not override).
- If either side is not an object, the higher layer wins.

<Callout type="tip" title="Clearing a platform_extras key">

`platform_extras` uses a shallow merge and ignores `null` in the overlay. This means a higher
layer cannot "unset" a lower-layer key via `null`; it can only override with a non-null value.

</Callout>

## Platform extractor options (`platform_extras`) {#platform-extractor-options-platform-extras}

`platform_extras` is sourced and merged from these places:

- Platform layer: `platform_config.platform_specific_config`
- Template layer: `template_config.platform_overrides[platform_name]`
- Streamer layer: `streamers.streamer_specific_config.platform_extras`

The same merge function is applied each time in layer order.

<Callout type="tip" title="Account fields are not platform extras">

Account material lives in profiles. A configuration write that contains `cookies`,
`refresh_token`, `access_token`, `oauth_token`, `ttwid`, `device_id`, `session_cookies`,
`reauth_config`, `last_cookie_check_date` or `last_cookie_check_result` — or SOOP's `username`
and `password` — at any layer, including inside `platform_specific_config` or
`platform_extras`, is rejected with a validation error. The extractor receives these only from the
selected profile. Room passwords (`stream_password`, Bigo and TwitCasting `password`) are content
settings and stay.

</Callout>

## Credentials come from account profiles {#credentials-cookies-refresh-token-are-resolved-separately}

Cookies, refresh and access tokens, and SOOP logins are stored in account profiles that belong to
a platform. Each scope's [credential selection](#credential-selection-json) decides which profiles
a check uses; the selected profile's material is passed to the extractor, download and chat
collection, and never appears in `MergedConfig` or serialized config APIs. See
[Account profiles and selection](../concepts/configuration.md#account-profiles-and-selection).

## Player upstream proxy {#player-upstream-proxy}

Choosing **Server proxy** makes web and desktop playback connect the same way as URL
extraction: through the source's effective [proxy setting](../concepts/configuration.md#choosing-a-proxy).
Registered streamers use their resolved setting (including template and streamer choices);
other source URLs use the platform's setting when the platform is recognized, otherwise the global
one. Playback with an account goes through the connection its extraction used, the account's own
setting included, because platforms may sign stream URLs for that address. **Direct** playback
connects from the browser and does not use the server's proxy.

The original source URL is retained through HLS playlists, segments, and keys, so a
CDN URL does not accidentally select different settings. Configuration updates apply
to subsequent requests; reload a continuous FLV/MPEG-TS stream to change its existing
connection. A proxy that cannot be used fails playback rather than falling back to
direct access. The frontend and backend must be upgraded together for web playback.

## Streamer overrides: `streamer_specific_config` {#streamer-overrides-streamer-specific-config}

`streamer_specific_config` is an untyped JSON object. Unknown keys are ignored.

Supported keys that affect `MergedConfig`:

- `output_folder`, `output_filename_template`, `output_file_format`
- `min_segment_size_bytes`, `max_download_duration_secs`, `max_part_size_bytes`
- `record_danmu`, `danmu_statistics`, `download_engine`, `extractor`,
  `streamer_check_delay_ms`, `offline_check_count`, `offline_check_delay_ms`
- `proxy_route` (route object; see [Proxy route JSON](#proxy-route-json))
- `stream_selection_config` (JSON object)
- `download_retry_policy` (JSON object)
- `pipeline`, `session_complete_pipeline`, `paired_segment_pipeline` (JSON objects)
- `platform_extras` (JSON object)

`credential_selection` chooses the streamer's accounts (see below). Account fields such as
`cookies` and `refresh_token` are rejected here, as on every layer.

<Callout type="tip" title="Invalid JSON is ignored">

Most JSON fields in platform/template/global records are parsed best-effort. If JSON parsing
fails, the resolver logs a warning and falls back to defaults or the previous layer. The same
applies inside `streamer_specific_config`: a key whose value has the wrong shape is skipped and
the lower layer is inherited, rather than failing the whole resolve.

`platform_extras` is the exception. Its value is taken as-is rather than shape-checked, and the
merge falls back to "overlay wins" whenever either side is not an object — so a scalar or an
array there replaces the extras accumulated from the lower layers instead of being skipped.

</Callout>

## Engine and extractor selection {#engine-and-extractor-selection}

### `download_engine` {#download-engine}

`download_engine` is a string that selects which download engine configuration to use. It can be:

- A built-in engine type string (`ffmpeg`, `streamlink`, `mesio`)
- A custom engine configuration ID stored in the `engine_configuration` table

A request may also give an engine configuration's name; its ID is stored, so renaming the engine
later changes nothing. The same applies to `default_download_engine` and to the keys of
`engines_override`. An engine that does not exist is refused with `422`, and an engine that a
setting uses cannot be deleted. A setting stored earlier whose engine no longer exists falls back
to the built-in Mesio engine.

### `extractor` {#extractor}

`extractor` selects which extractor resolves the stream URL. It is independent of
`download_engine`, which only decides how the resolved URL is pulled. Valid values:

- `auto` (the default): dispatch on the URL regex registry
- `streamlink`: resolve through Streamlink

A layer that stores `NULL` or an empty string expresses no preference and inherits from the layer
below. An unrecognized name is logged and ignored the same way, so a typo degrades to inheritance
instead of failing the resolve.

### `engines_override` (template-only) {#engines-override-template-only}

Templates can provide `engines_override`, a JSON object of:

- `engine_id` -> `override_value`

When a download starts, the Download Manager checks whether there is an override entry for the
selected engine ID. If so, it:

1. Loads the base engine config (default config for built-in types, DB config for custom IDs)
2. Applies the override with JSON Merge Patch semantics: nested objects are merged key by key,
   and a `null` in the override removes that key
3. Creates a dedicated engine instance for that override, keyed by a hash of the override so its
   circuit-breaker state stays separate from the un-overridden engine

<Callout type="tip" title="null means something different here">

`engines_override` removes a key when the override sets it to `null`, whereas `platform_extras`
ignores `null` in the overlay.

</Callout>

## Credential selection JSON

Requests, responses and backups carry a selection as `credential_selection` in the configuration
it belongs to: on the platform configuration (as a JSON string), inside a template's
`platform_overrides[canonical_platform_name]`, or inside a streamer's `streamer_specific_config`.
Platform names are case-sensitive here; use the exact name returned by platform configuration.

Omitting `credential_selection` on update keeps both the stored account choice and its usage.
Sending `{ "mode": "inherit" }` clears both overrides. Responses omit `credential_selection`
when both settings inherit. To inherit the account and use it only for chat, send the following
in a template's platform override or a streamer's configuration.

```json
{
  "credential_selection": {
    "mode": "inherit",
    "usage": { "extraction": false, "media": false, "danmu": true }
  }
}
```

The optional `usage` object sits alongside `mode` for `inherit`, `fixed` and `pool`. Supply all
three booleans together. They control live checks and stream extraction (`extraction`),
recording and playback requests (`media`) and chat collection (`danmu`). The first explicit
group wins, starting with the streamer, then the template override for the exact platform,
then the platform. A selection without `usage` inherits the group even if it changes accounts.
If no layer sets it, the platform's `default_usage` from
`GET /api/credentials/capabilities` applies. Omit `usage` for `none`.

For example, this pool inherits its usage.

```json
{
  "credential_selection": {
    "mode": "pool",
    "credential_ids": ["profile-uuid-a", "profile-uuid-b"],
    "strategy": "priority",
    "failover": true,
    "max_attempts": 3,
    "anonymous_fallback": false
  }
}
```

Other policies are `{ "mode": "none" }`, `{ "mode": "inherit" }`, and
`{ "mode": "fixed", "credential_id": "profile-uuid-a" }`. Pools accept `priority`
or `round_robin`, require a nonempty unique ordered ID list, and accept 1–10 total attempts.
Omitted `strategy`, `failover`, `max_attempts`, and `anonymous_fallback` default to `priority`,
`true`, `3`, and `false`. When `anonymous_fallback` is `true`, a check falls back to an
unauthenticated request if every account in the pool is unavailable or fails.
A one-member pool is valid. Unknown modes/fields are rejected. A selection that names a missing
profile or another platform's profile fails with HTTP 409 `CREDENTIAL_REFERENCE_INACCESSIBLE`
and lists the configuration that selects it. Disabled profiles may remain referenced, but are
unavailable at execution time. A selected profile cannot be deleted: the request fails with HTTP 409
`CREDENTIAL_PROFILE_REFERENCED` and lists the selecting configurations. A streamer whose URL moves
it to another platform loses its own selection and inherits on the new platform, even if the
request repeats the old selection; a streamer that is deleted stops selecting immediately. See
[selection and inheritance](../concepts/configuration.md#account-profiles-and-selection).

On the `streamlink` platform only a streamer can override the account choice, using `none` or `fixed`. A
selection on that platform or in a template's `platform_overrides["streamlink"]`, or a pool on a
Streamlink streamer, fails with HTTP 422 `CREDENTIAL_SELECTION_PER_STREAMER`. Backup import moves
such selections onto the Streamlink streamers instead. A Streamlink streamer that inherits
its account uses the profile whose `sites` cover its URL, or none. Profiles take `sites` on create
and update (omitting it on update keeps them); only Streamlink profiles accept them, an invalid
site fails with HTTP 422, and a site another profile already has fails with HTTP 409
`CREDENTIAL_SITE_TAKEN`, naming that profile. For a Streamlink streamer,
`GET /api/credentials/selection` also returns `site`: the streamer's host, the site that decides
its inherited account, and the profiles whose sites cover the host. See
[Streamlink accounts](../concepts/configuration.md#streamlink-accounts).

## Proxy route JSON {#proxy-route-json}

Each scope's proxy setting is `proxy_route`: a field of the global, platform and template
configuration, a key inside a streamer's `streamer_specific_config`, and a setting on
accounts (when created, edited, or created by QR login), notification channels (except email),
and upload steps (`rclone`, `rship`, `baidupcs`).

```json
{ "proxy_route": { "kind": "proxy", "id": "proxy-uuid" } }
```

`kind` is `inherit`, `direct`, `system` or `proxy`; only `proxy` takes an `id`, the ID of a
[saved proxy](../api/index.md#proxies). Unknown kinds and extra fields are rejected. The global
setting cannot be `inherit` (HTTP 422 `PROXY_ROUTE_INVALID`). For an account, `inherit` means
following the proxy of the recording that uses it. An omitted or `null` `proxy_route` keeps the
stored setting, whereas `{ "kind": "inherit" }` resets it. A streamer that inherits is returned
without `proxy_route`. Naming a proxy that does not exist fails with HTTP 422 `PROXY_NOT_FOUND`.
See [choosing how to connect](../concepts/configuration.md#choosing-a-proxy) for precedence.

The former `proxy_config` object is no longer read. A request that still sets it — on the global,
platform or template configuration, inside `streamer_specific_config`, or inside a template's
`platform_overrides` — fails with HTTP 422 `PROXY_CONFIG_REPLACED`, so a client cannot lose its
proxy silently; `null` is accepted and ignored. Backups written before saved proxies still carry
it and are [converted on import](../operations/backup-restore.md#proxies-in-backups).
