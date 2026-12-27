# Repository guidance

This file and the nested `AGENTS.md` files hold what the code does not show: commands, decisions and known traps. Tool-specific entrypoints should link here.

| Area | Location | Guide |
| --- | --- | --- |
| Backend: REST API, recorder, pipeline, SQLite | `rust-srec/`, including the `srec-*` crates in `rust-srec/crates/` | [backend rules](rust-srec/AGENTS.md) |
| CLIs | `strev-cli/` (package `strev`), `mesio-cli/` (package `mesio`), `danmaku-cli/` (package `danmaku-cli`, binary `danmaku`) | |
| Protocols, containers, platform extractors, download engine | `crates/*` | [library crate rules](crates/AGENTS.md), which link the guides of single crates |
| Web UI and desktop frontend | `rust-srec/frontend/` | [frontend rules](rust-srec/frontend/AGENTS.md) |
| Desktop app: window, tray, packages (Electron) | `rust-srec/desktop/` | [desktop rules](rust-srec/desktop/AGENTS.md) |
| Desktop app: the process that runs the backend | `rust-srec/desktop-host/` | [desktop host rules](rust-srec/desktop-host/AGENTS.md) |
| Documentation site | `rust-srec/docs/` | [docs rules](rust-srec/docs/AGENTS.md) |
| Application release or version bump | | [release skill](.agents/skills/release-rust-srec/SKILL.md), for the requested stage only |
| Reviewing, auditing or pruning tests | | [test review skill](.agents/skills/review-tests/SKILL.md) |

Project skills live in `.agents/skills`. `.claude/skills` is a symlink to it for Claude Code; edit only the files in `.agents/skills`. They are canonical even in tools that discover neither folder.

## Toolchain and command reference

Run Rust commands from the repository root:

```sh
cargo build --locked                         # default applications, excludes desktop
cargo fmt -p <package> -- --check
cargo clippy --locked -p <package> --all-targets -- -D warnings
cargo nextest run --locked -p <package> -E 'test(<test_name>)'
cargo test --locked -p <package> --doc       # nextest skips doctests
RUSTDOCFLAGS="-D warnings" cargo doc --locked -p <package> --no-deps --document-private-items
```

- For broad runs, replace `-p <package>` with `--workspace`.
- Use default features on Windows with the current OpenSSL prerequisites. On Linux, match the features in [pr.yml](.github/workflows/pr.yml), which is also the reference for CI targets and platform prerequisites.
- Node comes from [.nvmrc](.nvmrc) and pnpm from each `package.json`. Install with `pnpm install --frozen-lockfile`.
- After changing a Protobuf schema, [regenerate and check its consumers](CONTRIBUTING.md#common-commands-repo-root).
- Dependency hold: keep `parking_lot` on 0.12 while consumers still require it. Manual and transitive updates must respect this and the [frontend constraints](rust-srec/frontend/AGENTS.md#pitfalls) too, because [Dependabot's filters](.github/dependabot.yml) cover only its own proposals.

## Validation by task

Run the checks the change calls for and leave the full matrix to CI.

| Change | Local validation |
| --- | --- |
| Prose, agent rules | Check changed paths, commands, links and facts. No builds or tests. |
| Docs site | [Docs validation](rust-srec/docs/AGENTS.md#commands-and-validation) |
| Rust behavior | Formatting and Clippy on the affected packages, plus focused tests; [backend testing rules](rust-srec/AGENTS.md#testing) for test placement |
| Rust documentation or renamed items | Rustdoc on the affected packages; doctests when examples or their APIs change |
| Frontend | [Frontend validation](rust-srec/frontend/AGENTS.md#validation) |
| Desktop app | [App checks](rust-srec/desktop/AGENTS.md#commands), [host checks](rust-srec/desktop-host/AGENTS.md#commands) |
| Shared interfaces, dependencies, features | Affected consumers and platforms. Check production features separately, since test features can mask problems. |
| SQLite migrations | Upgrade and integrity checks; [table rebuilds](CONTRIBUTING.md#sqlite-table-rebuilds) have their own procedure |
| Version bump or release preparation | [Preparation checks](.agents/skills/release-rust-srec/references/prepare.md#validate-and-finish-preparation) |

For Rust changes, when to run them matters as much as which:

1. **While editing**, run only the focused tests for the code being changed. Skip `cargo check` when Clippy or a test run on the same code comes next; they report the same compile errors.
2. **When the change is complete**, run the checks from the table once, just before committing. If a crate change alters a value the backend stores or returns (durations, sizes, paths, events), include `cargo nextest run --locked -p rust-srec --test e2e`: the crate's own tests don't cover the backend's expectations.
3. **After a fix at that stage**, rerun the check that failed, plus formatting, Clippy and focused tests on the packages the fix touched. Don't repeat the whole set.

Add tests for realistic regressions in observable contracts, not for defaults, derives, third-party behavior or something another layer already asserts. Tests must be deterministic and offline. Before opening a PR that adds or substantially changes tests, [review the test diff](.agents/skills/review-tests/SKILL.md).

## Rust engineering conventions

- Use `src/foo.rs` with `src/foo/`, never `mod.rs`.
- Comments state constraints, invariants and non-obvious reasons, and must make sense to someone reading only the final file. Don't describe how the code differs from an earlier version ("preserve the existing behavior"); state the compatibility constraint itself. When an upstream issue explains a workaround, explain the constraint locally too.
- Keep the conversation, prompts and iteration history out of comments, PR descriptions and other maintainer-facing prose.
- No `unwrap()` / `expect()` in production paths. Use typed `thiserror` variants rather than flattening errors to strings, and keep errors in the crate that raises them (see the [backend conventions](rust-srec/AGENTS.md#conventions)). `anyhow::Result<()>` is fine at binary entrypoints.
- Don't silently discard a `Result`: propagate it, or recover explicitly and log.
- Use structured `tracing` fields. Never log tokens, cookies, stream keys or private data; `skip(...)` them in `#[instrument]`.

## Completion, commits, and cleanup

- Report any check that failed or could not run, and its impact.
- Commit, push or open a PR only when asked. A PR request covers the branch, commit and push. Include only the task's changes, and leave unrelated edits and untracked files alone.
- Omit AI-tool attribution, such as co-author trailers and generated-by footers, from commits and PR bodies.
- [Release publication](.agents/skills/release-rust-srec/references/publish.md) requires its own authorization.

## Release notes

For user-visible changes to the rust-srec application, update `rust-srec/docs/{en,zh}/release-notes/unreleased.md` together, following the [writing guide](.agents/skills/release-rust-srec/references/style.md). Fold follow-ups into existing entries. Omit a regression fix only when the cause is confirmed unreleased, and note the omission in the PR. CLI-only changes follow their own release lines.
