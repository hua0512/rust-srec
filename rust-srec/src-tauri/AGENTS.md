# rust-srec-desktop AGENTS.md

Applies to the desktop wrapper. The backend service conventions in the parent directory apply only when changing the embedded backend integration.

- Local mode (default) runs the backend in-process on `tauri::async_runtime`. Remote mode points the webview at another rust-srec server and starts no local database, lease or API.
- `src/main.rs` is a binary shim; keep its `windows_subsystem` attribute.

## CONVENTIONS
- **Ports**: bind the API to `127.0.0.1:0` and read back the resolved port for webview injection. Never hardcode it.
- **Persistence**:
  - `JWT_SECRET` generated and persisted in app data dir if not in env.
  - A `RuntimeLease` keyed on the SQLite database keeps a second backend (desktop or standalone server) off the same DB.
  - Shell-owned JSON files in the app data dir are written through `json_file::write_json_atomically`, each under its own write lock.
- **Auto-login**: `require_login` defaults to off; an existing settings file that cannot be read falls back to the defaults with it on. The local backend always runs in local desktop mode (`ServiceContainerConfig::local_desktop_mode`, set in the config literal in `run_desktop_backend_init`): an account that still has `must_change_password` is reachable only through in-process sessions, so a password login for it never succeeds, its other sessions are refused like revoked ones, and its API keys work. Password sign-in is required only while the stored `require_login` is on and the auto-login account has a password of its own (`password_sign_in_required`); every local-mode decision and the reported `requireLogin` use that rule. In local mode `update_desktop_settings` refuses `require_login` on while the account has no password; `set_desktop_password` sets the first one without the old password. Sessions issued without a password come only from the `desktop_auto_login` command, are listed in `local_desktop_sessions.json`, and are revoked before password sign-in becomes required. Commands that act on backend-supplied paths refuse to run in remote mode.
- **First-run rewrite**: Detect docker-default `/app/output` in DB and rewrite to `<app_data_dir>/output`.

## COMMANDS

Run Tauri commands from `rust-srec/`, with the frontend and platform prerequisites installed. Node and pnpm versions come from the root `.nvmrc` and frontend `package.json`.

- Dev: `cargo tauri dev` (starts the desktop frontend dev server itself)
- Build: `cargo tauri build`
- Check: `cargo check --locked -p rust-srec-desktop`

Start with the package check and relevant tests. Build the desktop frontend when its integration changes, and run a Tauri build for changes to packaging, capabilities or startup. Exercise changed startup or persistence behavior in the app.
