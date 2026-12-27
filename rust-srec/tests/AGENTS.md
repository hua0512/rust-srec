# Backend tests AGENTS.md

Applies to `rust-srec/tests/`. The [backend testing rules](../AGENTS.md#testing) say which layer a test belongs in and what to check before adding or removing one. The harness is described at the top of `e2e/support.rs`.

## E2E reliability

- Never reach the public network: create streamers with `enabled: false`; use `LocalHttpServer` or `ClosedPort` for outbound targets; use IP literals, not DNS names.
- Monitoring and recording scenarios enable streamers only in an app started with `TestApp::start_with(Seed::live())`, which routes every platform but the offline `support::FakePlatform` to a proxy that refuses everything. They use `#[tokio::test(flavor = "multi_thread", worker_threads = 2)]` and shut the app down before the fake platform drops.
- Never sleep for a fixed time: use `eventually` with `WAIT`.
- Each test starts its own `TestApp` and ends with `shutdown()`.
- Don't mutate the process environment. The suite relies on nextest's process-per-test model. A scenario that relies on an environment variable's default adds it to `DEFAULT_ONLY_ENV` in `tests/e2e/support.rs`, so an exported value fails the run with a clear message instead of a confusing assertion.
