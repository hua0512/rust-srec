# Basic configuration {#configuration}

Start with a working installation and [one successful recording](./first-recording.md). Set these defaults before adding more streamers.

## Choose where recordings are saved

Open **Settings → Global → Output Folder** and choose a writable recording directory. Docker uses `/app/output` inside the container; the Compose file maps it to the host's `OUTPUT_DIR`. A fresh systemd installation uses `/var/lib/rust-srec/output`. Existing installations retain the folder saved in their database.

Use `{streamer}/%Y-%m-%d` within your output layout to group recordings by streamer and date. Use `%H-%M-%S_{title}` as the filename template. See [filename placeholders](../reference/filenames.md) and [storage paths](../operations/storage.md).

## Choose an engine and recording limits

Keep Mesio for the first recording unless the platform requires another engine. Compare compatibility and features in [Recording engines](../concepts/engines.md).

Set download concurrency to a value your network and disk can sustain. Use duration or part-size limits to split long recordings. Detailed defaults and units are in the [settings reference](../reference/settings.md).

## Add platform credentials when needed

Use the relevant [platform guide](../platforms/) to determine whether login or cookies are required. Add accounts as profiles on the platform page. Select an account at the platform level when several streamers share it; choose a different one in a template or streamer when they need different accounts. See [account profiles](../concepts/configuration.md#account-profiles-and-selection).

## Reuse settings with templates

Create a template for shared recording settings and assign it to the relevant streamers. A streamer override takes precedence over its template. See [Configuration layers](../concepts/configuration.md) for inheritance rules and when changes take effect.

## Optional recording features

- Enable [danmu recording and statistics](../guides/danmu.md) to capture chat.
- Add [recording schedules](../guides/schedules.md) to limit recording hours.
- Create a [workflow](../concepts/pipeline.md) for conversion, thumbnails, or uploads.
- Configure [notifications](../concepts/notifications.md) for recording failures or storage alerts.

After changing the setup, verify another recording and confirm its files appear in the expected directory.

<LegacySection id="basic-configuration">

This section is now in [Make Your First Recording](./first-recording.md).

</LegacySection>

<LegacySection id="adding-your-first-streamer">

This section is now in [Make Your First Recording](./first-recording.md).

</LegacySection>

<LegacySection id="global-settings">

This section is now in [Settings reference](../reference/settings.md#global-settings).

</LegacySection>

<LegacySection id="file-configuration">

This section is now in [Settings reference](../reference/settings.md#file-configuration).

</LegacySection>

<LegacySection id="danmu-statistics">

This section is now in [Settings reference](../reference/settings.md#danmu-statistics).

</LegacySection>

<LegacySection id="resource-limits">

This section is now in [Settings reference](../reference/settings.md#resource-limits).

</LegacySection>

<LegacySection id="concurrency-performance">

This section is now in [Settings reference](../reference/settings.md#concurrency-performance).

</LegacySection>

<LegacySection id="network-system">

This section is now in [Settings reference](../reference/settings.md#network-system).

</LegacySection>

<LegacySection id="retention">

This section is now in [Settings reference](../reference/settings.md#retention).

</LegacySection>

<LegacySection id="pipeline-configuration">

This section is now in [Settings reference](../reference/settings.md#pipeline-configuration).

</LegacySection>

<LegacySection id="environment-variables">

This section is now in [Environment Variables](../reference/environment.md#environment-variables).

</LegacySection>

<LegacySection id="general">

This section is now in [Environment Variables](../reference/environment.md#general).

</LegacySection>

<LegacySection id="paths">

This section is now in [Environment Variables](../reference/environment.md#paths).

</LegacySection>

<LegacySection id="shutdown">

This section is now in [Environment Variables](../reference/environment.md#shutdown).

</LegacySection>

<LegacySection id="network">

This section is now in [Environment Variables](../reference/environment.md#network).

</LegacySection>

<LegacySection id="security-auth">

This section is now in [Environment Variables](../reference/environment.md#security-auth).

</LegacySection>

<LegacySection id="login-throttling">

This section is now in [Environment Variables](../reference/environment.md#login-throttling).

</LegacySection>

<LegacySection id="token-expiration">

This section is now in [Environment Variables](../reference/environment.md#token-expiration).

</LegacySection>

<LegacySection id="browser-notifications-web-push-vapid">

This section is now in [Environment Variables](../reference/environment.md#browser-notifications-web-push-vapid).

</LegacySection>

<LegacySection id="backend-service">

This section is now in [Environment Variables](../reference/environment.md#backend-service).

</LegacySection>

<LegacySection id="resource-limits-docker">

This section is now in [Environment Variables](../reference/environment.md#resource-limits-docker).

</LegacySection>

<LegacySection id="filename-template-variables">

This section is now in [Filename Template Variables](../reference/filenames.md#filename-template-variables).

</LegacySection>

<LegacySection id="curly-brace-variables">

This section is now in [Filename Template Variables](../reference/filenames.md#curly-brace-variables).

</LegacySection>

<LegacySection id="percent-placeholders-ffmpeg-style">

This section is now in [Filename Template Variables](../reference/filenames.md#percent-placeholders-ffmpeg-style).

</LegacySection>

<LegacySection id="pipeline-destination-placeholders">

This section is now in [Filename Template Variables](../reference/filenames.md#pipeline-destination-placeholders).

</LegacySection>
