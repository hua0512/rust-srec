# Frequently Asked Questions

## Which address should I open?

For Docker deployments and source checkouts using the example `.env` files, open `http://localhost:15275`; the backend API listens on `http://localhost:12555/api` by default. See the [installation matrix](./installation.md#choose-a-deployment-method).

## What is the initial account?

Use `admin` / `admin123!`. You will be redirected to change the password, and other protected actions remain blocked until you do. Never expose an installation that still uses the default password.

The desktop app is different: when it records on your computer, it signs you in automatically, without this account's password. To protect the desktop app with a password, turn on **Ask for the password** under **Settings → Desktop** and set your own password when asked.

## Why did adding a streamer not immediately create a file?

Automatic recording begins only when the channel is live, monitoring is enabled, its schedule permits recording, and a download slot is available. Follow [Make Your First Recording](./first-recording.md) to distinguish an offline channel from a failed installation.

## Which channel URL should I use?

Use the direct channel or room URL, not a profile, recorded video, search result, or platform home page. The create form identifies the platform from the URL. See [Supported Platforms](../platforms/) for accepted forms and cookie requirements.

## Do I need FFmpeg or Streamlink?

The built-in Mesio engine does not need either tool. The standard Docker image contains the runtime tools supported by that image. For a binary or source installation, provide `ffmpeg` on `PATH` when selecting FFmpeg features, and provide `streamlink` when selecting Streamlink lookup or download behavior. See [External Tools](./installation.md#external-tools).

## Where are recordings stored?

The standard Docker configuration maps host `./output` to container `/app/output`. The standalone backend initializes a fresh database's recording folder from `OUTPUT_DIR` (default `./output`, saved as an absolute path). Existing databases retain their saved `output_folder`, with optional overrides in global, platform, template, and streamer settings. The resolved path shown by the application is authoritative. See [Storage and Capacity](../operations/storage.md).

## I freed disk space, but recording did not resume

Open **Settings → System Health** and inspect the output-root component:

- `storage_full`: free enough capacity and wait for the next probe; a restart is normally unnecessary.
- `not_found`: a host-side rename or replacement may have broken the bind mount; restart the container after verifying the mount source.
- `permission_denied`: correct ownership and mode on the host path.
- `read_only`: restore the filesystem to read-write operation.
- `timed_out`: investigate a stalled network mount or block device.

Streamers that the folder stopped resume by themselves once it can be written, usually within a minute, and also after a restart. There is no need to clear the error on each one. Streamers stopped for another reason, such as a removed account, stay stopped.

Only a full disk is detected while a recording is running: a write that fails with no space left reports `storage_full` immediately. The other kinds are found by the write test that runs at startup, and at recording start only when the output path still has a directory left to create — the pre-start check creates missing directories, and an existing directory passes it even when it is unwritable. Because the dated output directory usually already exists, a root that turns read-only or loses permissions under an active recording shows up as a failed recording first and normally appears here only after a restart.

Do not rename or replace the bind-mounted root while the container is running. Delete files inside the existing directory, use `docker exec`, or stop the service before changing the mount. See [Docker bind-mount troubleshooting](./docker.md#storage-cleanup).

## A previously working platform stopped recording

Platforms change without notice. Confirm the channel is live, inspect the streamer's check history and logs, refresh required credentials, and test whether the problem affects one channel or the whole platform. Search [GitHub issues](https://github.com/hua0512/rust-srec/issues) before filing a redacted report. Streamlink lookup can be a fallback where the platform page documents it.

## Can I expose Rust-Srec to the Internet?

Only after adding HTTPS, secure cookies, network restrictions, unique secrets, backups, monitoring, and an immediate default-password change. Start with [Production Deployment](../operations/production.md) and [Security](../operations/security.md). Do not publish the backend or Swagger merely because the example Compose file maps a host port.

## How should I upgrade?

Pin the same version for backend and frontend, read intervening release notes, take a consistent backup, and restore that snapshot if rollback is required. See [Upgrade and Rollback](../operations/upgrading.md).

## Is commercial support or an SLA included?

No commercial SLA, guaranteed response time, LTS branch, or end-of-life calendar is published. See [Support and Versions](../operations/support.md) for community channels and the diagnostic information to include.
