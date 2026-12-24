# rust-srec-desktop-host AGENTS.md

Applies to the program that runs the backend for the desktop app. Electron starts it as a child process and draws every window, menu and tray icon; this crate has no UI of its own. The backend service conventions in the parent directory apply only when changing the embedded backend integration.

- Local mode (default) runs the backend in-process. Remote mode points the page at another rust-srec server and starts no local database, lease or API.
- `src/main.rs` is a binary shim; keep its `windows_subsystem` attribute.

## CONVENTIONS
- **Protocol**: one JSON object per line. Requests arrive on stdin, replies and events leave on stdout (`src/protocol.rs`); the TypeScript side must match. stdout belongs to the protocol alone: `stdio::claim` sends everything else written to it, logs included, to stderr without ever blocking or failing the writer. Call it before anything can print.
- **Lifetime**: the host drains recordings and exits on `shutdown`, on a termination signal and when stdin closes, so a crashed shell never leaves a recorder running unseen.
- **Paths from the backend**: commands named `open_*` check the path and return it; the shell does the opening. They refuse to run in remote mode.
- **Ports**: bind the API to `127.0.0.1` on `--port`, `0` by default, and report the address in the `listening` event. The shell passes the previous port after a restart so an open page keeps its address and session; a port taken by someone else falls back to a free one. Never hardcode a port.
- **Persistence**:
  - `JWT_SECRET` is generated and kept in the app data dir if it is not in the environment.
  - A `RuntimeLease` keyed on the SQLite database keeps a second backend (desktop or standalone server) off the same DB.
  - JSON files in the app data dir are written through `json_file::write_json_atomically`, each under its own write lock.
- **Auto-login**: `require_login` defaults to off; an existing settings file that cannot be read falls back to the defaults with it on. The local backend always runs in local desktop mode (`ServiceContainerConfig::local_desktop_mode`, set in `src/boot.rs`): an account that still has `must_change_password` is reachable only through in-process sessions, so a password login for it never succeeds, its other sessions are refused like revoked ones, and its API keys work. Password sign-in is required only while the stored `require_login` is on and the auto-login account has a password of its own (`password_sign_in_required`); every local-mode decision and the reported `requireLogin` use that rule. In local mode `update_desktop_settings` refuses `require_login` on while the account has no password; `set_desktop_password` sets the first one without the old password. Sessions issued without a password come only from the `desktop_auto_login` command, are listed in `local_desktop_sessions.json`, and are revoked before password sign-in becomes required.
- **First-run rewrite**: Detect docker-default `/app/output` in DB and rewrite to `<app_data_dir>/output`.

## COMMANDS

- Check: `cargo clippy --locked -p rust-srec-desktop-host --all-targets -- -D warnings`
- Test: `cargo nextest run --locked -p rust-srec-desktop-host`. `tests/host.rs` starts the real program with a temporary data directory and talks to it over its pipes.
