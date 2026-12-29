# Security

Rust-Srec handles access tokens, platform cookies, notification credentials, recordings, and chat data. Treat the host and every backup as sensitive infrastructure.

## Authentication Boundary

- Change `admin` / `admin123!` immediately. The application enforces a password change for the initial account, but the default credential must still never be exposed to a network.
- Generate unique, random `JWT_SECRET` and `SESSION_SECRET` values of at least 32 characters. Rotating `JWT_SECRET` invalidates access tokens; plan the change as an outage for API clients.
- Access tokens are short-lived. Refresh tokens are rotating session credentials and must be protected like passwords.
- `AUTH_DISABLED=true` is only a local development escape hatch. The backend accepts it only with a loopback bind address; do not build production procedures around it. In that mode requests are refused unless their `Origin` is in the `API_CORS_ORIGINS` allowlist (or matches the request's own `Host`), and unless the `Host` is a loopback name or the configured bind address — the latter is what stops a DNS-rebinding page from reaching the unauthenticated API. Widen the allowlist only for origins you control.
- Repeated failed logins are throttled per account (5 failures per 15 minutes by default) and, much more loosely, per source address; a throttled attempt is answered with `429` and a `Retry-After` delay instead of another password hash. The source address is the TCP peer and `X-Forwarded-For` is not trusted, so behind the bundled frontend or any reverse proxy every login is attributed to the proxy — do not rely on the per-address budget to isolate clients. See [Configuration](../reference/environment.md#login-throttling).
- There is no external identity-provider integration (SSO/OIDC/SAML/MFA), and token role names do not restrict backend authority; see [Full Backend Access Is Administrative Access](#full-backend-access-is-administrative-access) and [Scope and Limits](./support.md#scope-and-limits).

Login attempts for unknown users perform the same bounded Argon2 verification
work as current-format passwords. Unknown users and incorrect passwords return
the same credential error; disabled-account status is returned only after the
correct password is supplied. Throttled requests still avoid password work.

## Full Backend Access Is Administrative Access

An authenticated login session or a full-access API key grants administrative
authority over the backend's processes and files. Grant either only to people
and integrations trusted to act as the operating-system account running the
backend. Token role names do not restrict this authority, and there is no
separate operator role for managing recordings without executable configuration
access; see [Scope and Limits](./support.md#scope-and-limits).

This authority includes direct execution through an `execute` pipeline step and
request-supplied tool executable or config paths (such as custom rship or BaiduPCS-Go
binaries — configure only trusted executables). It also includes indirect
execution: engine and processor settings can select tool binaries, presets can
contain command steps, and configuration imports can introduce these settings
for later recordings or jobs. File paths, upload destinations, and move/delete
steps can read, transfer, replace or remove data accessible to the service
account. A configuration import or preset from another source therefore needs
the same review as code that will run on that account.

Read-only API keys have a restricted endpoint/tool allowlist; use them when an
integration only needs the supported read operations. They do not provide a
recording-operator role. See [API keys and MCP](../api/api-keys-mcp.md). Operating
system permissions, service sandboxing, and container mounts limit the backend's
reach: run it with only the filesystem, network and device access it needs.
Full backend access does not itself grant privileges beyond that environment.

## Revocable Login Sessions

Access tokens and rotating refresh tokens belong to a durable login session.
Logging out revokes that session, including its already issued access tokens,
while leaving other devices signed in. Logout-all revokes every login session
and refresh token for the user. A password change revokes existing sessions in
the same database transaction and requires a new login. Disabling an account
also revokes its sessions; re-enabling it does not restore old tokens. Successful
configuration imports revoke all login sessions and refresh tokens.

Session authorization checks durable revocation and current user state on every
request that could grant access; a database failure cannot fall back to a cached
grant. These actions do not revoke separately managed API keys.

## Refresh Token Rotation

Clients must serialize refresh requests, including across tabs or server
instances, and save the replacement token before refreshing again. Consumption
of the old token and storage of its replacement commit together; a database
failure rolls both back. A session never has more than one usable refresh token.

A client may lose the response that carries the replacement, for example when
its connection drops. For `REFRESH_TOKEN_REUSE_GRACE_SECS` (default `60`) after
a token was consumed, presenting it again returns another token pair, as long as
the replacement has not been used. The replacement it supersedes is revoked, and
repeating the request does not extend the window. If the replacement has been
used, the request fails without closing a session. Set the variable to `0` to
refuse every reuse.

After that window, reuse is treated as theft and closes the login session the
token belongs to, including already issued access tokens. Other devices stay
signed in. Set `REVOKE_ALL_ON_REFRESH_TOKEN_REUSE=true` to close all of the
user's login sessions instead. Replaying a token from a session already closed by
logout never signs out other devices.

Download, log, and `/api/parse/danmu/ws` WebSockets revalidate their issuing session or API key every
five seconds, with a three-second deadline for each check. Revocation, expiry,
account restrictions, insufficient access, or a failed check closes the connection
even if it is blocked sending data. Log archive download grants are single-use,
last five minutes, and revalidate their issuing identity when consumed.

## Network and Session Security

Terminate TLS before the frontend, set `COOKIE_SECURE=true` only if the proxy does not send `X-Forwarded-Proto: https`, and restrict both host ports with a firewall. Keep the backend private unless direct API consumers need it. Do not expose Swagger, media proxy routes, or logs to anonymous Internet clients.

The bundled frontend container runs its application server under an unprivileged account (nginx still starts as root to bind port 80 and hands request handling to unprivileged workers) and answers every request, error responses included, with `Content-Security-Policy: object-src 'none'; base-uri 'self'; form-action 'self'`, `X-Content-Type-Options: nosniff`, and `Referrer-Policy: strict-origin-when-cross-origin`. If your reverse proxy sets those headers, configure them in one place only. The container does not restrict framing, so dashboards can embed the web interface; if you add a CSP `frame-ancestors` directive at the reverse proxy, account for the existing `Content-Security-Policy` header (for example, replace/merge it or add `X-Frame-Options`).

The stream proxy blocks private-network targets by default. Enabling `stream_proxy_allow_private_targets` allows authenticated users to make the service fetch internal addresses; enable it only for an explicit LAN-camera or restream use case.

Web and desktop playback relays use the source's [proxy setting](../concepts/configuration.md#choosing-a-proxy).
The backend validates each media target and redirect before fetching it. Without a proxy,
direct connections also check the addresses used by the connector. A saved proxy or the
system proxy is a trusted egress endpoint for everything sent through it, from live checks and
account sign-in to downloads and playback: it sees the platform traffic, can be on a private
network, and controls remote DNS and routing. Use only proxies you trust with your accounts,
and restrict access to internal destinations on the proxy too; the backend cannot verify a
different DNS answer on the proxy's network. Proxy logins stay on the backend. Web playlist
links use the browser session rather than embedding the backend access token.

Stream proxy and URL parsing share a global configuration snapshot for up to five
seconds. Application writes and committed imports invalidate it immediately.
Out-of-band database edits can take five seconds to become visible; expired
snapshots are not reused if refresh fails. Administrative reads remain fresh.

## Credential Refresh Storage

Cookies, tokens and logins are stored only in account profiles. A refresh saves
the new cookies and any returned tokens to the profile together; a failure leaves
the previous credentials intact, and tokens the provider did not return keep their
existing values. A refresh or login that finishes after the account was edited,
disabled, replaced or deleted is discarded instead of overwriting it. Configuration
writes that include account fields are rejected rather than stored.

## Secrets and Files

- Restrict `.env`, `DATA_DIR`, `CONFIG_DIR`, `LOG_DIR`, configuration exports, and backup media.
- On a systemd host the backend's secrets are in `/etc/rust-srec/rust-srec.env`, mode `0640` owned `root:rust-srec`: `JWT_SECRET`, the VAPID keys, and any tool-path override. Every assignment in it overrides the unit's own `Environment=` lines, so treat an edit there as a change to the service's configuration, not just to its secrets.
- `UMask=0027` in the shipped unit writes recordings `-rw-r-----`. They stay readable to the `rust-srec` group, so adding an account to that group grants it read access to every recording and to the state directory. Grant that deliberately rather than lowering `UMask=`.
- Saved proxies keep their usernames and passwords in plain text in the database and in configuration exports. The API and web interface show a proxy's username but never return its password.
- Account profiles (cookies, tokens and logins) and room passwords are present in configuration exports. Notification channels can contain SMTP passwords, bot tokens, webhook secrets, and custom headers.
- The Baidu Netdisk login session lives in BaiduPCS-Go's config directory (`BAIDUPCS_GO_CONFIG_DIR`, `/app/config/BaiduPCS-Go` in Docker) — protect and back it up like a cookie store. With **Remember for automatic re-login** enabled, the login material is additionally stored plaintext in the application database (`tool_credentials`), like platform cookies; logging out deletes it. Manual and automatic logins send credentials through stdin, never child arguments or environment variables. A private temporary config directory blocks CLI history and imports only the successful account into the original config; other accounts, settings and history remain intact. Temporary directories use owner-only permissions (0700 on Unix, a protected owner-only ACL on Windows) and are removed after child cleanup. An unconfirmed cleanup retains the private directory and keeps account operations locked until the backend restarts. Privileged host access and the configured executable remain trusted.
- rship remotes and credentials live in `rship`'s `config.toml` (`RSHIP_CONFIG`, `/app/config/rship/config.toml` in Docker), and its OAuth tokens and upload state checkpoints live in `RSHIP_STATE_DIR` (`/app/config/rship/state` in Docker) — protect and back up both like credential stores.
- Aliyun Drive OAuth tokens and upload state live in `aliyunpan`'s config directory (`ALIYUNPAN_CONFIG_DIR`, `/app/config/aliyunpan` in Docker) — protect and back up that directory like a credential store. Interactive browser OAuth logins stage into an owner-only temporary directory and atomically merge only the authenticated account into `aliyunpan_config.json`, preserving existing settings.
- The CloudDrive2 connection (server URL and API token) is stored in plain text in the application database (`tool_credentials`), like remembered Baidu Netdisk logins. The API and web interface never return the token, and errors and logs never contain it. Configuration exports leave it out; **Disconnect** deletes it. Anyone who can read the database can use the token with the permissions it has in CloudDrive2, so allow only what uploads need. Over plain HTTP the token travels unencrypted, so keep CloudDrive2 on the same host or a trusted network.
- The AList/OpenList connection used to sign STRM links (server URL and API token) is stored in the same table, also in plain text, and is handled the same way: never returned, never logged, left out of configuration exports, and deleted by **Disconnect**. Its token cannot be limited: it gives full admin access to the server. Protect the database accordingly, and reset the token on the server if the database may have been exposed. The token is sent when you connect and when the card checks the connection, so use HTTPS or a trusted network.
- Redact tokens, private URLs, usernames, cookies, and filesystem paths before sharing logs or screenshots.
- Run containers without unnecessary host mounts or device access. Add GPU devices only when the selected pipeline requires them.
- Review any `execute`, upload, move, or delete-source pipeline step as code with filesystem and network access.

The shipped [systemd unit](../getting-started/installation.md#systemd-service-linux) runs the service unprivileged with strict filesystem, capability, and syscall sandboxing — keep those unit hardening directives in place and grant write access one path at a time via `ReadWritePaths=`. Because `PrivateDevices=yes` hides `/dev/dri` and `/dev/nvidia*`, hardware transcoding requires a drop-in setting `PrivateDevices=no` plus a `DeviceAllow=` entry for the render node; treat that as a deliberate relaxation of the sandbox.

## Vulnerability Handling

Do not report suspected vulnerabilities in a public issue. Use [GitHub private vulnerability reporting](https://github.com/hua0512/rust-srec/security/advisories/new) and include the affected version, impact, and a minimal reproduction with secrets removed. Security fixes are applied to `main` and included in a subsequent release.

For operational evidence and limitations, also read [Data Governance](./data-governance.md) and [Support and Versions](./support.md).
