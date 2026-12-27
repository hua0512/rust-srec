# Suite pruning

Use this procedure for a dedicated reduction of a test suite. Preserve each behavior and keep batches small enough to review. A lower test count alone does not establish a speedup.

## 1. Set the scope and baseline

Use the agreed packages and target outcome. If the task is review only, deliver the inventory and stop there. For an authorized reduction, proceed within scope unless the user requested approval of the inventory. Flag proposed coverage trade-offs or out-of-scope deletions and continue independent work.

Measure before and after when performance is a goal. Compare like-for-like runs on the same hardware, features and concurrency.

- **Runtime**: use warm runs of `cargo nextest run --locked -p <package> --status-level pass`. Separate elapsed time from summed test durations. Include the backend E2E binary when moving work there.
- **Compilation**: use `cargo nextest run --locked -p <package> --no-run --timings` and compare the affected test units in `target/cargo-timings/`. Use an isolated checkout for controlled rebuilds. Preserve shared caches and user files.
- **CI**: compare relevant platforms when results are available. Add pending measurements later and qualify any performance claims.

## 2. Inventory and apply

Apply the [review criteria](../SKILL.md#assess-the-behavior) to each test in scope. Keep a compact record of each proposed removal or merge with its location, verdict, reason and covering assertions, or why it has no project contract.

- Verify each coverage claim against retained assertions. For a merge, compare the result with every original assertion on the base revision. Restore or keep any behavior missing from the replacement.
- For a regression, prefer demonstrating failure on the old behavior. For high-risk replacements or uncertain coverage, use a targeted negative case or an isolated mutation. Record what failed and why. Never commit a mutation. After restoring, give restored sources a fresh modification time and rebuild affected targets so Cargo cannot reuse a mutated binary.
- For an assertion that nothing happened, first prove the setup worked and the observation window elapsed. Recheck windows when shortening timers or changing limits.
- Remove newly unused test helpers. Run the affected package checks and focused tests. Run the full backend E2E binary if its shared support changed. Keep unrelated optimizations out of scope.

## 3. Recheck and report

Recheck all removals in a batch of 20 or fewer. For larger batches, sample at least 20 for a second pass, prioritizing security, concurrency, persistence and recovery. Compare the original with the retained assertions and check new E2E scenarios against the [E2E reliability rules](../../../../rust-srec/tests/AGENTS.md#e2e-reliability). Use the [reviewer's independence guidance](../SKILL.md#how-to-run). Repair any loss of coverage before delivery.

Report what changed, the evidence for retained coverage, review method, checks and limitations. Include the removal record and relevant measurements in the requested deliverable or PR. Follow the [usual delivery rules](../../../../AGENTS.md#completion-commits-and-cleanup).
