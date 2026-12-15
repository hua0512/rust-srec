# Repository guidance

## Scope and reading

Follow this guide and the `AGENTS.md` governing the area you touch, within the user's scope and higher-priority instructions. Read the applicable rules when entering an area and reuse them until they change. Tool-specific entrypoints should link here.

Use this map to find the relevant procedure or answer a concrete question. Consult just the sections, examples and locales the task needs.

| Area | Location / task-specific guidance |
| --- | --- |
| Backend: REST API, recorder, pipeline, SQLite | `rust-srec/`: package `rust-srec` and the `srec-*` crates in `rust-srec/crates/`; [backend rules](rust-srec/AGENTS.md) |
| CLIs | `strev-cli/` (package `strev`), `mesio-cli/` (package `mesio`), `danmaku-cli/` (package `danmaku-cli`, binary `danmaku`) |
| Protocols, containers, platform extractors, download engine | `crates/*`; [crate map and module guide](crates/AGENTS.md) |
| Web UI and desktop frontend | `rust-srec/frontend/`; [frontend rules](rust-srec/frontend/AGENTS.md) |
| Desktop wrapper | `rust-srec/src-tauri/`; [desktop rules](rust-srec/src-tauri/AGENTS.md) |
| Documentation site | `rust-srec/docs/`; [docs rules](rust-srec/docs/AGENTS.md) |
| Application release or version bump | [Release skill](.claude/skills/release-rust-srec/SKILL.md) for the requested stage only. For a routine changelog entry, see [release notes](#release-notes) below. |
| Reviewing tests before a PR, auditing a suite or pruning tests | [Test review skill](.claude/skills/review-tests/SKILL.md). Use the pruning procedure only for a dedicated suite reduction. |

These project skills are canonical even in tools that do not discover `.claude/skills` automatically.

## Toolchain and command reference

- Rust edition and minimum supported version: [Cargo.toml](Cargo.toml). Development toolchain and components: [rust-toolchain.toml](rust-toolchain.toml).
- Node: [.nvmrc](.nvmrc). pnpm and scripts: [frontend package.json](rust-srec/frontend/package.json) and [docs package.json](rust-srec/docs/package.json). Install dependencies when needed with `pnpm install --frozen-lockfile` in the relevant directory.
- After changing a Protobuf schema, [regenerate and check its consumers](CONTRIBUTING.md#common-commands-repo-root). `rust-srec/proto/` feeds both Rust and TypeScript. The two library schema directories feed their respective Rust crates.
- For dependency work, check [Dependabot's proposal filters](.github/dependabot.yml) and the [frontend constraints](rust-srec/frontend/AGENTS.md#pitfalls). Check manual and transitive updates against the same compatibility risks. Keep `cc` at 1.8.0 until MSVC builds under sccache work with a newer version, `parking_lot` on 0.12 while consumers still require it, and `notify-rust` on 4.18 while the Tauri plugins use zbus 5. Revisit these holds when the build issue or duplicate dependencies are resolved.
- Exact CI targets, platform prerequisites, and feature combinations live in [.github/workflows/pr.yml](.github/workflows/pr.yml). Release build combinations live in the corresponding `.github/workflows/release-*.yml` files. Consult these when reproducing CI or changing build/release behavior.

Run Rust commands from the repository root. Replace `<package>` and `<test_name>` with the affected package and test filter:

```sh
cargo build --locked                         # default applications, excludes desktop
cargo build --locked -p <package>
cargo fmt -p <package> -- --check
cargo clippy --locked -p <package> --all-targets -- -D warnings
cargo nextest run --locked -p <package>
cargo nextest run --locked -p <package> -E 'test(<test_name>)'
cargo test --locked -p <package> <test_name>  # fallback if nextest is unavailable
cargo test --locked -p <package> --doc       # when doctests are affected
cargo doc --locked -p <package> --no-deps --document-private-items
```

Use `cargo fmt -p <package>` when applying formatting and review the diff for unrelated edits. Use `--release` for release-mode behavior or artifacts. Use default features on Windows with the current OpenSSL prerequisites. On Linux, match the relevant CI feature selection. The full `--all-features` Rustdoc job runs on Linux.

For broad build, Clippy and test runs, replace `-p <package>` with `--workspace --exclude rust-srec-desktop`. Check workspace formatting with `cargo fmt --all -- --check`. Use `cargo build --locked --workspace` when the scope includes desktop and its prerequisites are available.

Run/debug examples:

```sh
cargo run --locked -p rust-srec --bin rust-srec
cargo run --locked -p strev -- --help
cargo run --locked -p mesio -- --help
cargo run --locked -p danmaku-cli -- --help
```

Frontend and docs commands are in their respective `AGENTS.md` files. [CONTRIBUTING.md](CONTRIBUTING.md) contains contributor setup and broader local command examples.

## Validation by task

Select local checks by changed behavior and affected consumers. Leave the full integration matrix to CI.

| Change | Local validation |
| --- | --- |
| Agent rules, prose, spelling | Review the diff; verify affected paths, commands, links, and factual claims. No Rust/frontend build or new tests solely for prose changes. |
| Docs structure, rendering or release pages | Follow [docs validation](rust-srec/docs/AGENTS.md#commands-and-validation) for site checks and when to preview. |
| Rust behavior | Check formatting and Clippy on the affected packages and run focused tests. Follow the [backend testing rules](rust-srec/AGENTS.md#testing) for backend test placement. |
| Rust documentation or renamed items | Check affected packages with Rustdoc for broken references (set `RUSTDOCFLAGS` to `-D warnings`). Run doctests when examples or the APIs they exercise change. Nextest skips doctests. |
| Frontend behavior | Follow [frontend validation](rust-srec/frontend/AGENTS.md#validation) for formatting, lint, focused tests and conditional type or build checks. |
| Desktop wrapper | Follow [desktop checks](rust-srec/src-tauri/AGENTS.md#commands) for the affected shell, integration or packaging behavior. |
| Shared interfaces, dependencies, features | Check affected consumers and platform combinations. Check production features separately when test features could mask problems. Widen to the workspace when impact is broad or hard to bound. |
| SQLite migrations | Migration upgrade/integrity checks; for table rebuilds use the conditional procedure in [CONTRIBUTING.md](CONTRIBUTING.md#sqlite-table-rebuilds). |
| Version bump or release preparation | Follow the [preparation checks](.claude/skills/release-rust-srec/references/prepare.md#validate-and-finish-preparation). A version-only bump needs version and lockfile checks. |

Add or adjust tests for realistic regressions in observable contracts. Avoid repeating defaults, derives, third-party behavior or identical assertions at another layer. When existing coverage or a manual check suffices, report how it verifies the change. Prefer deterministic, offline tests. Put Rust unit tests beside the module and integration tests under the crate's `tests/`. Use Tokio's test harness for async tests and bound waits that could hang.

Before opening a PR that adds or substantially changes tests, [review the test diff](.claude/skills/review-tests/SKILL.md). Reuse passing checks unless the change, a failure or an unresolved risk warrants another run.

## Rust engineering conventions

- Use rustfmt defaults and idiomatic names. Group explicit imports as `std`, external crates, then `crate`/`super`.
- Prefer extending an existing module unless the change introduces a separate logical component. Use `src/foo.rs` / `src/foo/`; do not introduce `mod.rs` files.
- Comments explain the current behavior and its rationale: invariants, caller contracts, ordering constraints, and non-obvious reasons. Avoid restating code, narrating a chat/PR history, or past-facing wording such as "preserve the existing behavior" or how the code differs from an earlier or unshipped revision; state the actual backwards-compatibility constraint instead. A comment must make sense to someone reading only the final file. A relevant upstream issue may support a workaround, but explain the constraint locally so the comment stands on its own.
- Do not leak our conversation, prompt, or iteration history into code comments, pull request descriptions, or other maintainer-facing prose. Write for readers who have not seen the conversation.
- Collapse nested `if` statements with let chains when equivalent and clearer, following Clippy. Keep stylistic cleanup within the task's changed area.
- Prefer explicit types over string-based APIs; validate strings at boundaries. Prefer `Arc<T>` for shared ownership and release locks before `.await` where possible; never hold a synchronous mutex guard across an await.
- Do not introduce `unwrap()` / `expect()` in production paths. Propagate errors with context and use targeted `thiserror` variants before flattening errors to strings. `anyhow::Result<()>` is acceptable at binary entrypoints.
- Do not silently discard an unhandled `Result`. Use `?` for propagation or an explicit recovery path with appropriate logging/metrics. `let _ = call()?;` propagates errors and discards the success value; use `call()?;` when no binding is needed. Propagation alone does not require a duplicate log.
- Keep errors in the crate that raises them. For backend wrapping and path-aware I/O, follow the [backend conventions](rust-srec/AGENTS.md#conventions).
- Use structured `tracing` fields. Add `#[instrument]` where context is useful, with `skip(...)` for secrets or unsuitable fields. Log-and-continue only when proceeding is safe; redact tokens, cookies, stream keys, and private data.
- Preserve runtime and architecture boundaries and the existing allocator setup. Avoid blocking async handlers and unnecessary allocations in hot paths. Prefer borrowing or `Bytes` for byte-oriented data.

## Completion, commits, and cleanup

- **Review only**: deliver findings, evidence, limitations and recommendations. Honor any requested approval boundary before editing.
- **Implementation**: finish the agreed scope, update affected docs and generated outputs, run the relevant checks and inspect the final diff. Fix failures caused by the change and recheck them. Report the result and any remaining risk.
- **Blockers**: continue independent work and use available alternative checks. Ask only for a missing decision or permission that affects the next step. Reuse existing authorization. Identify any blocked check, its impact and what would resolve it. A required check that failed or could not run remains outstanding.
- **Delivery**: follow the requested endpoint. A PR request includes a task branch, commit and branch push. Review staged hunks and include only the task's changes. Omit AI-tool attribution such as tool co-author trailers or generated-by footers in commits and PR bodies. [Release publication](.claude/skills/release-rust-srec/references/publish.md) requires its own authorization.
- **Cleanup**: remove only disposable artifacts created by this task. Preserve pre-existing edits, untracked work, data and caches. Avoid unrelated formatting or cleanup. A clean working tree is optional. Commit only as part of the authorized delivery.

## Release notes

For user-visible changes to the rust-srec application, update `rust-srec/docs/{en,zh}/release-notes/unreleased.md` together. Use the [writing guide](.claude/skills/release-rust-srec/references/style.md) for wording, UI labels and checks. Fold follow-ups into existing entries. Omit a regression fix only when the cause is confirmed unreleased, and note the omission in the PR. CLI-only changes follow their own release lines.
