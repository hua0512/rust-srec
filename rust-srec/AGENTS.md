# Backend AGENTS.md

These rules apply to `src/`, `crates/srec-*`, `tests/`, `migrations/`, `proto/` and backend build/deployment files in this package. The frontend, docs and desktop wrapper have their own guides.

The backend is split into layered `crates/srec-*` crates, composed by the thin root crate `rust-srec`. Each crate depends only on crates in lower layers; `tests/integration/domain_boundaries.rs` lists the layers and enforces the exact allowed dependencies. The [architecture page](docs/en/development/architecture.md) describes the crates.

## CONVENTIONS
- **Wiring**: production services are wired through `ServiceContainer` (`src/services/container.rs`); focused tests may construct a service directly. `src/backend.rs` is the facade shared by the server binary and `src-tauri`.
- **Errors**: Each crate's error type holds the failures that originate in that crate, `Core(CoreError)` for the shared kinds (not found, validation, conflict, ...) and one wrapper per lower crate error it propagates, such as `Db(DbError)`. Add a variant to the crate that raises the failure. The `From` impls move a wrapped `CoreError` up to `Core` and a wrapped `DbError` up to `Db`, so match a shared kind as `Error::Core(CoreError::NotFound { .. })` at any layer. Root `rust-srec`'s `crate::error::Error` is `srec_api::ServerError`. Map errors to HTTP statuses and codes in `crates/srec-api/src/api/error.rs`.
- **Path-related I/O**: use the raising crate's `io_path(op, path, source)` to retain the operation and path.
- **Migrations**: New schema changes go in new files in `migrations/`. Never edit a shipped migration. SQLx checksums applied migrations, so correct it with another new file.
- **Table rebuilds**: Follow the [table rebuild procedure](../CONTRIBUTING.md#sqlite-table-rebuilds) for any migration that rebuilds a table. Rebuilding `streamers`, `template_config`, `platform_config` or `credential_profiles` always needs its `-- no-transaction` / `PRAGMA foreign_keys=OFF` form; inside SQLx's default transaction the rebuild deletes or fails on the account selections that reference those tables.
- **Pipeline step inputs**: the DAG gives each step the merged *outputs* of the steps it `depends_on` (`ready_steps` in `crates/srec-pipeline/src/repositories/dag.rs`). Transform steps output only their new file (remux returns no passthrough), rclone copy/sync pass their inputs through, and rclone move outputs nothing. So a `delete` step after a transform deletes the converted result, not the recording. To delete the source after converting, use the transform's own flag (`remove_input_on_success`, `delete_source_xml_on_success`, `delete_source_videos_on_success`); the workflow editor warns about the other pattern (`components/pipeline/workflows/delete-warning.ts`).

## TESTING
Pin each behavior at the highest layer that can reach it without the public network:
1. **End-to-end, `tests/e2e/`**: the default for anything observable through the REST API or WebSockets: status codes, API error `code`s, JSON the frontend reads, persisted effects read back through the API, and auth/security outcomes. `support::TestApp` starts the real backend in-process (fresh SQLite, `ServiceContainer`, JWT-authenticated server on an ephemeral loopback port); tests talk to it only over HTTP. Write one scenario per test, asserting the precise contract.
2. **Database integration, `tests/integration/`**: repository and migration contracts on real SQLite, one module per suite in a single test binary.
3. **Unit tests beside the module**: only for logic the E2E suite cannot reach offline: engine and extractor behavior, external-tool argument building and output parsing, state machines, time math, concurrency, cancellation and fault injection. Keep one focused test per behavior.

Before adding a test:
- Extend an existing test when it already sets up the scenario: a table row or a few assertions cost milliseconds, while a new E2E test starts its own app (about 0.3 s) and a new unit test adds to its crate's test-build compile time.
- Pin a route's status codes, error `code`s and JSON in E2E, not in a unit test that calls the handler or router in-process. Unit tests stay for what E2E cannot reach: modes and settings `TestApp` does not start (desktop mode, environment parsing), fault injection, races, cancellation and time math.
- For a regression, prefer a failing run on the old behavior and a passing run after the fix. Check that the intended assertion fails. For new behavior, exercise representative success and failure cases. Use an isolated mutation when high-risk replacement coverage or an ambiguous assertion needs stronger evidence.
- Don't wait on real timers set in seconds. Configure the delay in milliseconds, or give the component a test-only setting, so the test finishes in well under a second.
- Reuse the existing fixtures before writing a new one: `TestApp` and its `Seed`s for E2E, and the migration template in `srec-sqlite` (`test_migration_template`) for unit tests that need a migrated database.

Rules:
- Before removing a test, verify that each project contract is asserted by a retained E2E, integration or unit test. The same endpoint or flow alone is insufficient. If coverage is partial, extend the retained test first or keep the original. Never weaken or delete E2E tests to make a change pass.
- E2E reliability:
  - Never reach the public network: create streamers with `enabled: false`; use `LocalHttpServer` or `ClosedPort` for outbound targets; use IP literals, not DNS names.
  - Monitoring and recording scenarios enable streamers only in an app started with `TestApp::start_with(Seed::live())`, which routes every platform but the offline `support::FakePlatform` to a proxy that refuses everything. They use `#[tokio::test(flavor = "multi_thread", worker_threads = 2)]` and shut the app down before the fake platform drops.
  - Never sleep for a fixed time: use `eventually` with `WAIT`.
  - Each test starts its own `TestApp` and ends with `shutdown()`.
  - Don't mutate the process environment. The suite relies on nextest's process-per-test model. A scenario that relies on an environment variable's default adds it to `DEFAULT_ONLY_ENV` in `tests/e2e/support.rs`, so an exported value fails the run with a clear message instead of a confusing assertion.
- For a confirmed bug outside the agreed fix scope, use a `known_bug_*` test with `#[ignore = "bug: …"]` that asserts the correct behavior. CI's tool-gated tests exclude `known_bug_` tests. The fix removes the ignore and renames the test.
- Commands: `cargo nextest run --locked -p rust-srec --test e2e`; one area: `-E 'test(/^auth::/)'`.

## COMMANDS
- **Run (Dev)**: `cargo run --locked -p rust-srec --bin rust-srec`. Set `JWT_SECRET`, or `AUTH_DISABLED=true` with a loopback `API_BIND_ADDRESS`. Other variables and defaults are in the [environment reference](docs/en/reference/environment.md).
- **Docker**: `docker compose up -d` (from `rust-srec/`)
