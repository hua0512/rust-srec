---
name: review-tests
description: Review test diffs before a PR, audit a selected suite for realistic regression coverage, or guide an explicitly scoped reduction in tests.
---

# Review tests

Identify which tests protect project behavior that static checks and other tests could miss. A review delivers findings. Apply changes only within the agreed implementation scope.

## How to run

- **Pre-PR review**: judge the added or substantially changed tests against the base (e.g. `git diff <base>...HEAD`, including relevant uncommitted changes separately). Read related fixtures, consumers and covering assertions as needed for evidence.
- **Targeted audit**: assess the requested packages or directories. Check relevant higher-layer coverage, such as `rust-srec/tests/` or the mesio harnesses, where it could cover the same behavior.
- **Suite reduction**: use the [pruning procedure](references/suite-pruning.md) for a dedicated reduction. Routine deduplication needs just the coverage checks below, cleanup and focused validation.

Prefer independent read-only review for high-risk changes when authorized and available. Otherwise self-review against the base and identify the review method. If independent review was explicitly required and is unavailable, report it as outstanding and complete the checks you can.

## Assess the behavior

For each test, consider both questions.

1. **What realistic bug would make this test fail?** (Not "a literal changed" or "a mock wasn't called.")
2. **Why wouldn't TypeScript / Rust types, Clippy / oxlint, or an existing E2E / integration test catch it?**

The following patterns often add little value in a new test. For an existing test, first identify every project-specific assertion it protects.

- Restates struct/schema defaults, constructors, enum variants, or derived traits (`Default`, `Debug`, `Display`, `Clone`, `PartialEq`).
- Exercises standard-library, `serde`, Zod, React, axum/tower, or browser API behavior without non-trivial custom logic.
- Asserts static copy, translated strings, empty-state text, CSS classes, badge colors, or icon/label mappings that break on routine UI changes.
- Verifies pure prop/argument forwarding or checks only that a mocked dependency was called with the inputs the test supplied.
- Restates a validation or mapping table row for row (one row per entry of a macro or `match`), when one representative row already pins the mechanism.
- Duplicates a contract already exercised by `rust-srec/tests/e2e/`, `rust-srec/tests/integration/`, `crates/mesio/tests/`, or `crates/mesio/src/hls/engine/tests.rs`.

For duplicate coverage, cite the retained test and the lines that assert the same outcome under equivalent conditions. The same endpoint or flow alone is insufficient. For compatibility tests, check historical inputs explicitly. For example, login with a newly generated hash does not verify that hashes from older installations still work.

If coverage is partial, name the gap and extend the retained test before removing the original. Preserve the original when evidence is uncertain. Use an isolated negative check or mutation for high-risk replacements or ambiguous assertions when needed.

Mark a test **KEEP** when it pins:
- Binary/wire protocol parsing edge cases, malformed inputs, or backwards-compatible wire/cookie formats.
- Security, auth, redaction, path containment, or session concurrency invariants.
- Non-trivial state machines, DAG/layout/time math, stream-repair operator invariants, cancellation, backpressure, or fault injection.
- Subtle UI/form bugs that pass types and lint (dirty-state tracking, `null`-reset vs inherit/override merging, IME/keyboard/focus traps, reconnect lifecycles).
- Offline-unreachable backend/engine wiring that E2E cannot exercise (such as external-tool argument building, output parsing, or engine config propagation), and modes or settings the E2E harness does not start.

Also flag a test that is **slow for its signal**: a fixed sleep, a wait on a real timer set in seconds, thousands of iterations guarding a property the code cannot violate, or per-test setup (such as running every migration) that a shared fixture could do once. Propose the fix (a millisecond setting, polling, a smaller input, a shared fixture) alongside the verdict.

## Verdicts

- **DELETE**: cite equivalent assertions in retained unit, integration or E2E tests, or explain why the test protects no project-specific contract. Never remove unique coverage to make a check pass.
- **MERGE**: several unit tests check one behavior with different inputs; fold them into one table test that keeps every assertion of the tests it replaces (diff their asserts against the base branch).
- **EXTEND**: when an existing E2E scenario can exercise the behavior, propose the missing assertions there. Verify the replacement covers every relevant case before removing a unit test.
- **REPLACE**: no existing E2E test fits; propose one new E2E scenario and list every unit test it replaces. A one-to-one replacement adds runtime (each E2E test starts its own app), so say whether it is still worth it.
- **KEEP**: give the reason from the list above.

## Output format

For a review report, group findings by file with exact test names and line numbers. For routine pre-PR checks, summarize the result and any unresolved issues.

- **Delete / Merge**: test name, location and reason, with the retained assertions and their lines where applicable.
- **Extend / Replace**: the target test or new scenario and what it must assert.
- **Slow for its signal**: test, duration if known, and the proposed fix.
- **Keep (checked)**: count of retained high-signal tests so the author knows they were reviewed.

When applying agreed deletions, remove newly unused helpers, fixtures, mocks and imports. Search for callers of test-only public helpers that the compiler may not flag. Follow [task-based validation](../../../AGENTS.md#validation-by-task) for the affected package and consumers.
