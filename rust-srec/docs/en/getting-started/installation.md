# Installation

## Choose a Deployment Method

| Method | Best for | Web interface | API |
|---|---|---|---|
| [Docker](./docker.md) | Most users and production hosts | `http://localhost:15275` | `http://localhost:12555/api` |
| [Desktop app](#desktop-app) | Recording on one personal computer | Built into the app | Internal to the app |
| Pre-built binary | Backend-only or custom deployments | Deploy the frontend separately | Backend default: `http://localhost:12555/api` |
| [systemd service](#systemd-service-linux) | Linux hosts running the backend without Docker | Deploy the frontend separately | `http://localhost:12555/api` |
| Source checkout with the example `.env` files | Development and contribution | `http://localhost:15275` | `http://localhost:12555/api` |

Docker maps the frontend's container port `80` and the backend's container port `8080` to the host ports shown above. Container ports are not addresses to open from the host.

## Docker (Recommended)

Docker packages the backend, frontend, and required runtime dependencies. Follow the [Docker deployment guide](./docker.md), then continue with [Make Your First Recording](./first-recording.md).

## Desktop App

The desktop app runs the recorder and the web interface together on Windows, macOS or Linux. Download the file for your system from [GitHub Releases](https://github.com/hua0512/rust-srec/releases):

| System | File | Notes |
|---|---|---|
| Windows 10 or later | `…-setup.exe` | Installs the app for your user account |
| | `….msi` | Installs the app for all users of the computer |
| | `rust-srec-desktop-portable-….zip` | Runs from any folder without being installed |
| macOS 13 or later | `rust-srec-desktop-aarch64-….dmg` | For Apple silicon |
| | `rust-srec-desktop-x86_64-….dmg` | For Intel processors |
| Debian 12, Ubuntu 22.04 or later | `….deb` | Install it with `sudo apt install ./<file>` |
| Fedora, openSUSE | `….rpm` | Install it with `sudo dnf install ./<file>` or `sudo zypper install ./<file>` |
| Other Linux distributions | `….AppImage` | Make it executable and start it. Prefer the packages where they fit: some distributions, such as Ubuntu 24.04, do not let an AppImage use the browser engine's sandbox |

On Linux, choose the `x86_64` or `aarch64` (ARM) file.

At the first start, the app asks for the first streamer and shows where recordings will be saved: a `Rust-Srec` folder in your videos folder, unless you choose another one. You can change it later under **Settings → Desktop**. The app needs no `.env` file: it generates its own `JWT_SECRET` and listens only on the local machine. Files you save from the app, such as configuration backups and log archives, go to your **Downloads** folder and never replace a file already there.

- **Closing the window:** the app goes on recording from its tray icon, or from the menu bar on macOS. It asks once whether you want this, and **When I close the window** changes it. Quitting waits until running recordings are saved.
- **Memory in the tray:** after 5 minutes in the tray, the app unloads its window to free memory, unless something in it is playing or not saved yet. Recording goes on, and the window opens again where you left it. Turn this off with **Save memory in the tray** (**Save memory in the menu bar** on macOS) under **Settings → Desktop**.
- **Password:** the app signs you in automatically. If other people use the computer, turn on **Ask for the password** under **Settings → Desktop** and set your own password when asked.
- **FFmpeg:** the Linux packages bring a copy along. The app uses it to play HEVC video, and for everything else when no FFmpeg is installed. On Windows and macOS, [install FFmpeg](#external-tools) for post-processing and to play HEVC where the system cannot.
- **Updating:** install the new version over the old one. The Windows setup has the app finish its recordings and quit first; elsewhere, quit it yourself. Your settings and recordings stay.
- **Changed files:** on Windows and macOS, the app checks parts of its program archive as it loads them and stops if a check fails, which can happen before a window opens. Install the app again if that happens; your settings and recordings stay. This check covers only the archive and is not available on Linux. It does not prove where a download came from either, because the packages carry no publisher's signature, so download them only from GitHub Releases.
- **One at a time:** only one copy can run, and it cannot share a database with a standalone backend. To use the app as a window to a rust-srec server instead, choose **Use a server** under **Settings → Desktop**.

## Pre-built Binaries

Download a package from [GitHub Releases](https://github.com/hua0512/rust-srec/releases). Packages are published for Linux, Windows, and macOS on the architectures listed with each release.

The `rust-srec` executable runs the backend. A complete browser-based installation also needs the frontend or the Docker deployment. Generate a unique `JWT_SECRET` of at least 32 characters before exposing the backend to another machine.

When the standalone backend creates a fresh database, it initializes the recording folder from `OUTPUT_DIR`, or `./output` if unset or blank. Relative paths are saved as absolute paths resolved from the startup working directory. Later starts preserve the saved setting, even if `OUTPUT_DIR` changes. Change an existing installation's recording folder in **Settings → Global → Output Folder**.

## Check a Download {#check-a-download}

A signed release has two more files on [GitHub Releases](https://github.com/hua0512/rust-srec/releases): `SHA256SUMS`, a list of checksums, and `SHA256SUMS.sig`, its signature. **A release without both files is not signed, and no release has been signed so far.** For such a release, you can only rely on GitHub having the right files.

To check a signed release, you need `ssh-keygen` from OpenSSH, which most systems include:

1. Put your download, `SHA256SUMS` and `SHA256SUMS.sig` in one folder.
2. Save the project's public keys from `https://docs.srec.rs/release-signers` in the same folder. Never take them from the release itself. As long as that address has no keys, no release is signed and there is nothing to check.
3. Check the signature, with the tag of the release that you wanted in place of `rust-srec-vX.Y.Z`. In PowerShell, put the command in `cmd /c '…'`.

   ```bash
   ssh-keygen -Y verify -f release-signers -I rust-srec-release -n rust-srec-vX.Y.Z -s SHA256SUMS.sig < SHA256SUMS
   ```

   Go on only if it answers `Good "rust-srec-vX.Y.Z" signature for rust-srec-release`.
4. Calculate the checksum of the very file that you want to open:
   - **Linux:** `sha256sum <file>`
   - **macOS:** `shasum -a 256 <file>`
   - **Windows:** `Get-FileHash <file>` in PowerShell
5. Find the line in `SHA256SUMS` that ends with the full name of that file. Its checksum must be the same, all 64 characters. Upper and lower case do not matter. If no line has exactly that name, the file is not part of the signed release, even if other files are.

If a step fails, do not open the file. Download it again from GitHub Releases and [report it](https://github.com/hua0512/rust-srec/issues) if it fails again. This does not remove the warnings that Windows and macOS show for apps without a publisher's signature.

## systemd Service (Linux)

The repository includes `rust-srec/rust-srec.service`, a hardened unit that runs the pre-built backend binary as a system service. It supervises the backend only; deploy the frontend separately or use Docker for a complete browser installation.

### Install

Run as root from the directory holding the downloaded `rust-srec` binary and `rust-srec.service`:

```bash
useradd --system --home-dir /var/lib/rust-srec --shell /usr/sbin/nologin rust-srec
install -D -m 0755 rust-srec /opt/rust-srec/rust-srec
install -d -m 0750 -o root -g rust-srec /etc/rust-srec
umask 027 && printf 'JWT_SECRET=%s\n' "$(openssl rand -hex 32)" \
  > /etc/rust-srec/rust-srec.env
chown root:rust-srec /etc/rust-srec/rust-srec.env
install -D -m 0644 rust-srec.service /etc/systemd/system/rust-srec.service
```

On a reinstall, where `/var/lib/rust-srec` or `/var/log/rust-srec` survive from an earlier install, take ownership before the first start:

```bash
[ -d /var/lib/rust-srec ] && chown -R rust-srec:rust-srec /var/lib/rust-srec
[ -d /var/log/rust-srec ] && chown -R rust-srec:rust-srec /var/log/rust-srec
```

Skipping this leaves systemd to fix the ownership itself during unit start, and on a large recordings tree that can outlast the start timeout and fail the start.

Then start the service:

```bash
systemctl daemon-reload && systemctl enable --now rust-srec
```

The account's home directory has to be `/var/lib/rust-srec` and has to be writable — rclone, rship, BaiduPCS-Go, and aliyunpan rewrite their state and session files there. The unit also sets `ALIYUNPAN_CONFIG_DIR=/var/lib/rust-srec/aliyunpan` because `aliyunpan` otherwise falls back to its binary directory whenever `~/.config/aliyunpan` or `~/.aliyunpan` does not yet exist (bare-metal runs outside systemd should set `ALIYUNPAN_CONFIG_DIR` or pre-create `~/.config/aliyunpan`). The install directory under `/opt` cannot serve as a home; the unit's hardening keeps it read-only.

`StateDirectory=` and `LogsDirectory=` create `/var/lib/rust-srec`, `/var/lib/rust-srec/output`, and `/var/log/rust-srec` on each start, so a fresh host needs nothing pre-created.

`/etc/rust-srec/rust-srec.env` is loaded through `EnvironmentFile=`. The service refuses to start without `JWT_SECRET`, so that file is mandatory in practice. Web Push (VAPID) keys and any `*_PATH` override for external tools (such as ffmpeg, rclone, rship, streamlink, BaiduPCS-Go, or aliyunpan) belong there too. Every assignment in it overrides the unit's own `Environment=` lines.

The Docker Compose installer defaults `RUST_SREC_DIR` to `./rust-srec`, though the [Docker guide](./docker.md#installer) shows `/opt/rust-srec` as an example. Pick a different path if both deployments share a host and you install Docker into `/opt/rust-srec`.

Verify the service:

```bash
systemctl status rust-srec
journalctl -u rust-srec --since "5 min ago"
curl http://localhost:12555/api/health/live
```

### Set the Recording Directory

Fresh databases use `OUTPUT_DIR=/var/lib/rust-srec/output`. Existing databases keep their saved `output_folder` (including an older `/app/output` default from Docker); update **Settings → Global → Output Folder** to `/var/lib/rust-srec/output` or an existing, `rust-srec`-owned volume listed under `ReadWritePaths=`, and keep `RUST_SREC_OUTPUT_ROOTS` aligned so the output-root write gate stays healthy. For a collection past a few hundred GB, mount a separate volume under `ReadWritePaths=` rather than nesting it inside `/var/lib/rust-srec`.

### What the Unit Sets

| Variable | Value |
|---|---|
| `DATABASE_URL` | `sqlite:///var/lib/rust-srec/rust-srec.db` |
| `LOG_DIR` | `/var/log/rust-srec` |
| `OUTPUT_DIR` | `/var/lib/rust-srec/output` |
| `RUST_SREC_OUTPUT_ROOTS` | `/var/lib/rust-srec/output` |
| `ALIYUNPAN_CONFIG_DIR` | `/var/lib/rust-srec/aliyunpan` |
| `API_BIND_ADDRESS` | `0.0.0.0` |
| `API_PORT` | `12555` |
| `RUST_LOG` | `info` |
| `RUST_SREC_SHUTDOWN_TIMEOUT_SECS` | `30` |
| `RUST_SREC_SHUTDOWN_FORCE_RESERVE_SECS` | `2` |

Override any of them in `/etc/rust-srec/rust-srec.env`. `TimeoutStopSec=35` must stay larger than `RUST_SREC_SHUTDOWN_TIMEOUT_SECS`; raising one without the other lets systemd send `SIGKILL` while recordings are still being finalized.

### File Permissions and Hardening {#file-permissions}

`UMask=0027` writes recordings `-rw-r-----`, readable only by `rust-srec` and its group. Add readers (such as a media scanner) to the `rust-srec` group, or override `UMask=` in a drop-in. See [Security](../operations/security.md) for the unit's full sandboxing rules, `ProtectSystem=strict` details, and GPU transcoding overrides.

## Build from Source

### Requirements

- [rustup](https://rustup.rs/). The repository pins its toolchain in `rust-toolchain.toml`, and rustup installs and selects it automatically on the first `cargo` command. Any other Rust installation must be 1.95 or newer, the `rust-version` declared in the workspace `Cargo.toml`.
- Git and a C/C++ compiler. CMake and `protoc` are not needed.
- Node.js 26 and the pnpm version declared in `rust-srec/frontend/package.json` when running the frontend.
- Several gigabytes of free disk space for dependencies and build artifacts.

Install the native build tools for your operating system:

```bash
# Debian or Ubuntu
sudo apt-get install git build-essential

# Fedora or RHEL
sudo dnf install git gcc gcc-c++

# macOS
xcode-select --install
```

On Windows, install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload, then Rust with the default MSVC host. Build with the default features; `--all-features` needs extra OpenSSL build tools on Windows.

For the desktop app, the tool-gated tests and other contributor setup, see [Development Environment](../development/setup.md).

### Build and Configure the Backend

```bash
git clone https://github.com/hua0512/rust-srec.git
cd rust-srec
cargo build --locked --release -p rust-srec
```

The backend loads `.env` using `dotenvy`, which searches the **current working directory** and parent directories upward — it does **not** search down into `rust-srec/`. Place `.env` where you plan to launch the binary:

```bash
# Option A: place .env in the repository root and run from the root
cp rust-srec/.env.example .env

# Option B: place .env inside rust-srec/ and run from rust-srec/
cd rust-srec && cp .env.example .env
```

Replace `JWT_SECRET` in `.env` with a random value of at least 32 characters.

Important backend settings:

| Variable | Purpose | Example-file value |
|---|---|---|
| `JWT_SECRET` | Signs access and refresh tokens; required | Replace the placeholder |
| `DATABASE_URL` | SQLite database location | `sqlite:./srec.db` |
| `API_BIND_ADDRESS` | Network interface to listen on | `0.0.0.0` |
| `API_PORT` | API port | `12555` |
| `OUTPUT_DIR` | Initial recording folder for a fresh standalone database. Does not override saved settings | `./output` |
| `RUST_LOG` | Log level | `info` |

Generate a secret with `openssl rand -hex 32`. In PowerShell:

```powershell
$bytes = New-Object Byte[] 32
[Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
-join ($bytes | ForEach-Object { "{0:x2}" -f $_ })
```

Start the backend from the directory holding your `.env`:

```bash
# If .env is in the repository root:
./target/release/rust-srec

# If .env is inside rust-srec/:
cd rust-srec && ../target/release/rust-srec
```

### Run the Frontend for Development

```bash
cd rust-srec/frontend
cp .env.example .env
pnpm install --frozen-lockfile
pnpm dev
```

Replace `SESSION_SECRET` in the frontend `.env`. Its API settings already point to backend port `12555`; Vite serves the development UI on port `15275`.

## External Tools

The built-in Mesio download engine does not require Streamlink, and **Chat to subtitles** (`danmaku_factory`) converts danmaku XML to ASS subtitles built-in without installing an external DanmakuFactory binary (external DanmakuFactory CLI overrides are deprecated). Install external tools only for features you select:

- Install `ffmpeg` and make it available on `PATH` (or set `FFMPEG_PATH`) when using FFmpeg processors or an FFmpeg-based workflow outside the Docker image.
- Install `streamlink` and make it available on `PATH` when selecting the Streamlink download engine or extractor.
- Install [rclone](https://rclone.org/) and make it available on `PATH` (or set `RCLONE_PATH`) when using the `rclone` cloud-storage upload processor.
- Install [rship](https://hua0512.github.io/rship/) and make it available on `PATH` (or set `RSHIP_PATH`) when using the `rship` multi-cloud upload processor.
- Install [BaiduPCS-Go](https://github.com/qjfoidnh/BaiduPCS-Go) and make it available on `PATH` (or set `BAIDUPCS_PATH`) when using the `baidupcs` Baidu Netdisk upload processor.
- Install [aliyunpan](https://github.com/tickstep/aliyunpan) and make it available on `PATH` (or set `ALIYUNPAN_PATH`) when using the `aliyunpan` Aliyun Drive upload processor.
- The Docker image contains its supported runtime tools; do not install them on the host for a standard Docker deployment.

## Next Step

Open the web interface for your deployment method and follow [Make Your First Recording](./first-recording.md). For Internet-facing or long-running hosts, complete the [Production Deployment](../operations/production.md) checklist first.
