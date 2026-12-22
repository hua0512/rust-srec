# Contributing

Thanks for taking the time to contribute!

This repository is a Rust workspace containing the recorder backend, three CLIs, and multiple library crates.
The web UI and desktop wrapper live under `rust-srec/frontend` and `rust-srec/src-tauri`.

## Ways to contribute

- Report bugs and regressions (include repro steps and logs)
- Propose features / UX improvements
- Improve docs (typos, missing setup steps, clarifications)
- Submit pull requests (bug fixes, improvements, new features)

## Before you start

Please avoid sharing secrets. Redact tokens, cookies, stream keys, private URLs, and any personal data from logs/config.

For a larger external contribution (new platform support, pipeline changes, DB migrations) whose scope has not been discussed, propose an issue to align with maintainers. An existing issue, task description, or explicit maintainer request can already establish that scope; no additional issue or confirmation is needed. Agents should not post an issue on the contributor's behalf without authorization.

## Development setup

See [Development Environment](https://docs.srec.rs/en/development/setup) for the per-OS prerequisites (Linux, Windows, macOS), external tools for tool-gated tests, and optional build speed-ups. In short:

- Git and Rust via rustup; the toolchain is pinned in [rust-toolchain.toml](rust-toolchain.toml) and the minimum supported version is recorded separately in [Cargo.toml](Cargo.toml)
- For the web UI, desktop wrapper, or docs site: Node.js from [.nvmrc](.nvmrc) and pnpm from the relevant `package.json` `packageManager` field

## Common commands (repo root)

Choose the scope using [Validation by task](AGENTS.md#validation-by-task). The workspace examples below cover broader integration work; replace `--workspace --exclude rust-srec-desktop` with `-p <package>` for a local package change. Prose-only changes do not require Rust builds or tests.

Check formatting (use `cargo fmt -p <package> -- --check` for one package):

```bash
cargo fmt --all -- --check
```

Build:

```bash
cargo build --locked
```

Lint with default features:

```bash
cargo clippy --locked --workspace --exclude rust-srec-desktop --all-targets -- -D warnings
```

Tests:

```bash
cargo test --locked --workspace --exclude rust-srec-desktop
```

If you have `cargo-nextest` installed, use it for the test suite:

```bash
cargo nextest run --locked --workspace --exclude rust-srec-desktop
```

The backend's end-to-end suite starts the real server in-process and drives it over HTTP, without network access: `cargo nextest run --locked -p rust-srec --test e2e`. See the [backend testing rules](rust-srec/AGENTS.md#testing) for which layer a new test belongs in.

Nextest does not run doctests. When examples or the APIs they exercise change, run `cargo test --locked -p <package> --doc`. Exact CI features and platform prerequisites are maintained in [.github/workflows/pr.yml](.github/workflows/pr.yml); Linux CI enables selected TLS fallback features. Follow the Windows feature restriction in [AGENTS.md](AGENTS.md#toolchain-and-command-reference).

Generated Protobuf code is tracked. Builds do not require `protoc`. After editing a schema, choose the package and outputs by source directory.

| Schema directory | Rust package | Additional output |
| --- | --- | --- |
| `rust-srec/proto/` | `srec-api` | TypeScript under `rust-srec/frontend/src/api/proto/gen/` |
| `crates/platforms/proto/` | `platforms-parser` | — |
| `crates/clouddrive2/proto/` | `clouddrive2` | — |

Run `UPDATE_GENERATED_PROTOS=1 cargo nextest run --locked -p <package> --lib -E 'test(generated_protos)'` in a POSIX shell, or set the variable for this invocation in your shell. Run the same test with the variable unset to check for stale Rust output. For application schemas, also run `pnpm -C rust-srec/frontend proto:gen` or reuse the generation step in `build:desktop`. Review the generated diff and include the affected outputs in the change.

`crates/platforms/proto/douyin.proto` follows the schema in Douyin's web client. `node scripts/sync-douyin-proto.mjs` updates the declared field numbers and types from live.douyin.com, `--check` only reports differences, and `--full FILE` saves Douyin's entire schema for reference.

## Frontend (optional)

The web UI is in `rust-srec/frontend`. These are setup and command examples; see its [agent guide](rust-srec/frontend/AGENTS.md#validation) for when each check applies.

```bash
pnpm -C rust-srec/frontend install --frozen-lockfile
pnpm -C rust-srec/frontend fmt:check
pnpm -C rust-srec/frontend lint
pnpm -C rust-srec/frontend test
pnpm -C rust-srec/frontend build
```

## Desktop wrapper (optional)

The Tauri project is in `rust-srec/src-tauri`. A plain Cargo build compiles the wrapper and embeds whatever is in `rust-srec/frontend/dist-desktop` (an empty directory when the desktop frontend has not been built), so build the frontend first when you need a working app:

```bash
# Requires frontend deps installed (see Frontend section).
pnpm -C rust-srec/frontend build:desktop
cargo build --locked -p rust-srec-desktop
```

In [PR CI](.github/workflows/pr.yml), Windows checks formatting and runs Clippy, tests and a Cargo build for the desktop crate. The Linux frontend job runs `build:desktop` when its own path filter matches. For startup or packaging changes, follow the [desktop guide](rust-srec/src-tauri/AGENTS.md#commands) and exercise the app. A Tauri build runs `beforeBuildCommand` to build the frontend.

## Reporting bugs

When filing an issue, please include:

- What you expected to happen vs what happened
- Minimal reproduction steps (ideally with a public test URL)
- Version information (git SHA or release version)
- Your OS, CPU architecture, and Rust version (`rustc -V`)
- Relevant logs (redacted)

If this involves the web UI or desktop app, also include:

- Node/pnpm versions
- Browser version (web) or desktop OS details (Tauri)

## Pull requests

Keep PRs focused and easy to review.

- One logical change per PR when possible
- Include tests for behavior changes where practical
- Update docs when changing flags/config/API behavior
- Run the checks appropriate to the changed behavior and consumers; report failures or unavailable checks with their impact

If a change affects multiple surfaces (backend + frontend + desktop), call that out clearly in the PR description.

Use the [completion, commit, and cleanup rules](AGENTS.md#completion-commits-and-cleanup) for agent-assisted work. Review the final diff and keep unrelated work out of the commit; existing local changes do not need to be removed to finish a task.

## SQLite table rebuilds

Read this procedure when a migration rebuilds an existing SQLite table. Ordinary schema changes still go in new migration files; never edit a shipped migration because SQLx verifies its checksum on existing installations.

- Preserve the old table's data, indexes, and triggers. `DROP TABLE` removes its triggers, so a create-copy-drop-rename must recreate them as well as the indexes.
- When a rebuild needs foreign keys disabled to avoid cascading into child tables, set `PRAGMA foreign_keys=OFF` outside a transaction. Use SQLx's `-- no-transaction` marker at the start of the file, then manage the rebuild in its own `BEGIN` / `COMMIT` and restore foreign-key enforcement afterward.
- Rebuilding `streamers`, `template_config`, `platform_config` or `credential_profiles` always needs that form. Connections enable foreign keys and `PRAGMA foreign_keys` is a no-op inside SQLx's default per-migration transaction, so dropping the old table there deletes the account selections in `credential_selections` / `credential_selection_members` that reference it, or fails on them. Create the new table, copy, drop the old one and rename the new one into place, recreate the `streamers` selection triggers with the other triggers, and check `PRAGMA foreign_key_check` in the fixture test. `later_migrations_keep_account_selections` in `rust-srec/tests/integration/credential_profile_migration.rs` runs every later migration over seeded selections.
- Account for replay: SQLx records the migration version only after a `-- no-transaction` script returns. Make the migration safe to rerun after interruption or completion, including temporary tables and indexes; `DROP TABLE IF EXISTS <t>_new` and `CREATE INDEX IF NOT EXISTS` can help, but do not alone prove replay safety.
- Exercise the upgrade on representative fixtures, including related rows and triggers, and check retained data and behavior. Query `PRAGMA foreign_key_check` and assert that it returns no violations. A pragma inside the migration is insufficient because SQLx discards its result set.
- When correctness depends on historical data distributions or upgrade states not represented by fixtures, rehearse on a suitably redacted real database copy before shipping. If that evidence is unavailable, finish independent implementation and fixture checks, document the missing release validation, and do not claim the migration is ready to ship. Never use the live database for this rehearsal.

## Code style / conventions

- Prefer error propagation with context over `unwrap()` / `expect()` in production paths
- Use structured logging (`tracing`) and avoid logging secrets
- Follow existing module/layout conventions in the area you touch
