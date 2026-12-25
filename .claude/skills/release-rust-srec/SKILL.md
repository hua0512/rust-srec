---
name: release-rust-srec
description: Plan, draft notes for, prepare, or publish rust-srec application releases and version bumps. Excludes strev/mesio/danmaku releases.
---

# Release rust-srec

This is the canonical application release procedure. Paths below are relative to the repository root. Read only the material needed for the requested stage.

## Select the requested outcome

- **Plan**: Recommend a version and summarize release scope, compatibility implications, and unresolved evidence. Use read-only inspection; do not bump versions, reset unreleased notes, commit, or tag.
- **Draft notes**: Follow the [release-notes style guide](references/style.md) to write or refine the requested release-note draft. Preserve the workspace version and unreleased staging unless the user also requested release preparation.
- **Prepare**: Follow [preparation and validation](references/prepare.md) to apply the version and release-document changes and deliver the reviewed result. If the request is only a version bump, update the version and lockfile without promoting or resetting notes. Commit/open a PR when that is part of the existing request.
- **Publish**: Check [preparation](references/prepare.md) on the intended revision and reuse completed work. Follow [publication](references/publish.md) through the requested endpoint. Drafting or preparing alone does not authorize publication. Reuse explicit authorization. If scope is unclear, finish authorized steps and ask only about the unresolved decision.

## Sources and release scope

- **Version**: root `Cargo.toml` `[workspace.package].version`. Backend and desktop manifests inherit it with `version.workspace = true`; preserve that instead of adding version literals. `rust-srec/desktop/package.json` holds the one exception, which the bump script updates and the packages show.
- **Notes**: `rust-srec/docs/{en,zh}/release-notes/unreleased.md` is the curated draft. Promote its relevant items, verifying them against the changes that will actually be released. Commit subjects alone are not a replacement for user-facing notes.
- **Tags**: use `rust-srec-vX.Y.Z`. Bare `vX.Y.Z` tags are from another lineage; `strev-v*`, `mesio-v*`, and `danmaku-v*` are separate releases.
- **Release body**: `.github/workflows/release-rust-srec.yml` publishes `rust-srec/docs/release-notes-body.md` directly.

## Release baseline

Check the baseline when deciding whether a regression shipped, reconciling staged work with a release, planning a release or preparing its notes. Reuse verified evidence for the same target and tag state. A wording edit or a version-only bump needs no history audit.

1. Compare local application tag names and object IDs (`git for-each-ref --sort=-version:refname --format='%(objectname) %(refname)' 'refs/tags/rust-srec-v*'`) with the release remote (`git ls-remote --refs --tags <remote> 'rust-srec-v*'`). Resolve gaps in relevant refs or history before drawing conclusions. Never overwrite a conflicting tag.
2. Select the applicable published tag reachable from the target revision. Use `git log <last-tag>..<target>` and the relevant changes or previous notes to check what will ship and what was already announced. For a regression, check whether a release on that line contains the cause or an equivalent backport.
3. An empty local `git tag --contains <sha>` result is inconclusive. If the baseline cannot be verified, keep the candidate entry for review, state the gap and continue independent work. Resolve unsupported claims before treating the notes as ready.

## Version choice

Use an explicitly requested version. Otherwise recommend patch for fixes/reliability/dependency-only changes, minor for new user-facing features, and explain any breaking-change or migration implications using the project's versioning conventions.

For a large release, independent drafting or review is optional when delegation is available and authorized. Apply the same evidence and locale checks in either case.
