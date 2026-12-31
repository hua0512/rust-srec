# rust-srec-desktop AGENTS.md

Applies to the Electron app: its window, menus, tray icon, notifications and packages. The page it shows is the desktop build of [`../frontend`](../frontend/AGENTS.md), and the recorder runs in [`../desktop-host`](../desktop-host/AGENTS.md), a process of its own.

## CONVENTIONS

- **Who decides**: settings, license, updates, boot failures and the texts of the tray, notifications and quit question belong to the host. The shell shows them and passes answers back; `src/main/texts.ts` holds only what must be said when the host cannot.
- **Bridge**: `../frontend/src/desktop/bridge-types.ts` is the contract with the page. Commands are served in `src/main/commands.ts`, which accepts them only from the app's own page.
- **Page**: sandboxed, without Node, on `app://rust-srec`. Its storage and its place in the API's default CORS list belong to that origin. Links leave it only through `src/main/security.ts`, and only as `http(s)` addresses.
- **Ending**: always go through `quit()` in `src/main/main.ts`, which waits for the host to finish its recordings. Never end the host's process instead.
- **Window**: it may not exist, for example after a start in the tray or once `Hibernation` has released it. State that has to outlive it belongs to the shell or the host. Only `MainWindow` touches the `BrowserWindow`.
- **Integrity**: Electron compares the header of `app.asar` with the hash in its program (Windows) or `Info.plist` (macOS), and each file with the header as it reads it. Not covered:
  - Linux, where Electron does not check the archive.
  - The other files of the app, the host included.
  - Someone who can write to the app's folder. The packages have no publisher's signature, so they can change the program with its hashes and fuses.
- **Contents**: `scripts/package-audit.mjs` compares every byte of `app.asar` with the hashes in its header and lists the files that a package may have. `pnpm package` fails with damage, any other file, links that lead out, secrets and folders of the machine that built it. Add a new kind of file there on purpose. This finds mistakes and damage when it runs, and does not make Linux check the archive when the app starts.
- **Signed checksums**: `scripts/release-draft.mjs` makes the draft of a signed release and never changes one that is there. `scripts/release-checksums.mjs` signs and checks its files, see [publication](../../.agents/skills/release-rust-srec/references/publish.md#signed-releases). It must never call a release without a signature signed.
- **Environment of the host**: an AppImage's own variables are removed, because the user's FFmpeg and Streamlink would load its libraries.

## NAMES THAT UPGRADES DEPEND ON

A change of any of these leaves two apps behind or breaks links, autostart or downloads:

- App ID `com.hua0512.rust-srec` (also the data folder), link scheme `rust-srec`, autostart entry `rust-srec`.
- Linux: package `rust-srec`, `/usr/bin/rust-srec-desktop`, `rust-srec.desktop`, icon `rust-srec-desktop`.
- Windows: the MSI's `upgradeCode`, `perMachine: true`, folder `Program Files\rust-srec` and Start menu link `rust-srec\Rust-Srec`; the name in `package.json`, which electron-builder uses for the setup's folder and uninstall key.
- macOS: `rust-srec.app/Contents/MacOS/rust-srec-desktop`.
- Release files `rust-srec-desktop-<Rust target>.<ext>`, `…-setup.exe` and `rust-srec-desktop-portable-<Rust target>.zip`.

## PITFALLS

- **Tests use builds**: `pnpm test:app` starts `dist/`, `../frontend/dist-desktop` and `target/debug/rust-srec-desktop-host` as they are. Build whichever you changed first.
- **Linux dependencies**: the package lists in `electron-builder.yml` replace electron-builder's defaults. A machine for development has all of them installed, so check a change in a bare container.
- **glibc**: the released host for Linux is built on Ubuntu 22.04. One built on a newer system does not start there.
- **`installer.nsh`**: electron-builder adds the folders of its NSIS plugins after this file is included, so calls to `nsProcess` have to be in a macro that expands later, such as `customHeader`.
- **Bundled FFmpeg**: `scripts/ffmpeg.mjs` pins a build by its checksum. Its download disappears after two years; take a build from the last day of a month, since the others go after two weeks.
- **Electron**: only the newest three major versions get security fixes. With a new major version, adjust `build.target` in `vite.config.ts` and check the oldest macOS and Windows versions in the [installation guide](../docs/en/getting-started/installation.md#desktop-app).

## COMMANDS

Node and pnpm versions come from the root `.nvmrc` and `package.json`. Install the dependencies here and in `../frontend`.

- Dev: `pnpm dev` (builds the host and starts the frontend's dev server itself)
- Checks: `pnpm fmt:check`, `pnpm lint`, `pnpm typecheck`, `pnpm test`
- App tests: `pnpm build && pnpm test:app`. They open windows; on Linux, `dbus-run-session -- xvfb-run pnpm test:app` keeps them off your screen and away from your tray.
- Packages for the current system: `pnpm package`, into `release/`. The rpm needs `rpmbuild`.
- Start an installed or unpacked app and wait for its data: `node scripts/check-package.mjs <program>`. On Windows and macOS it uses your own data folder, so run it there only on a machine that is thrown away.
- After `pnpm package`, show on a copy that a damaged archive is refused: `pnpm check:integrity`, with `--static` only by the audit and without a start. It starts nothing unless Electron uses the folders made for it, whatever `CI` says. On Linux it needs an X display (`dbus-run-session -- xvfb-run pnpm check:integrity`) and starts only the intact app. On macOS a copy that ran may become the one that opens links, so there it starts it only on a runner hosted by GitHub.
- Check the hashes and contents of an unpacked or installed app without starting it: `node scripts/package-audit.mjs <folder | rust-srec.app>`

For changes to packaging, [build-desktop.yml](../../.github/workflows/build-desktop.yml) installs, upgrades and starts every package.
