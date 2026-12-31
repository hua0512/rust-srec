# Publish a rust-srec release

Run commands from the repository root. Use this reference when publication is explicitly authorized; existing authorization remains valid.

Before tagging, ensure the intended release changes are committed on the target revision, the applicable checks in [preparation and validation](prepare.md) have passed, any additional pre-publication checks explicitly required by the user are satisfied, and the tag is not already assigned to a different revision. Unrelated untracked files are not a publication blocker. Do not publish with unresolved version/lockfile or release-content failures.

```sh
git tag rust-srec-vX.Y.Z
git push origin rust-srec-vX.Y.Z
```

Pushing the tag starts [the release workflow](../../../../.github/workflows/release-rust-srec.yml). Push only the intended release ref. If an operation fails or its outcome is uncertain, inspect the local and remote tag state before retrying. Never overwrite a release tag.

- **Tag push requested**: verify the remote tag points to the intended revision, inspect the matching workflow and report its current status. Distinguish a running workflow from a finished publication.
- **Completed publication requested**: follow the matching run to its conclusion, then verify the release and expected artifacts for that revision. Investigate failures and continue recovery within scope. If blocked, report the exact missing result and impact. A tag push alone leaves publication unverified.

If `rust-srec/docs/public/release-signers` exists on the tagged revision, the workflow ends with a draft, and publication is complete only after the [steps below](#signed-releases). Without that file it publishes at once, and the release is not signed. Never describe such a release as signed.

## Signed releases

`SHA256SUMS` lists all files of a release, and `SHA256SUMS.sig` is its SSH signature for that one tag. Both are made on the maintainer's computer, because the private key must never be in the repository, in GitHub or in a workflow. The signature shows that the maintainer released these files, not how they were built. Container images are not covered.

### Set up the key once

This needs its own authorization, and only the maintainer who will hold the key does it.

1. Outside the repository, run `ssh-keygen -t ed25519 -C rust-srec-release -f <private key>`, set a passphrase and keep an offline backup.
2. Add one line per key to `rust-srec/docs/public/release-signers`, with the type and key from `<private key>.pub`:

   ```text
   rust-srec-release namespaces="rust-srec-v*" ssh-ed25519 AAAA…
   ```

3. Merge it and check that `https://docs.srec.rs/release-signers` serves it before the next tag. Users take the key from there and not from the release, so that whoever can change a release cannot change both.

For a new key, add a line and keep the old one, or older releases can no longer be checked. Remove the line of a key that others may have, and say so in the release notes. Do not remove the file: releases would be published unsigned again.

### Start the workflow

Push the tag as above. A manual run has to be for the tag too: `gh workflow run release-rust-srec.yml --ref rust-srec-vX.Y.Z -f version=X.Y.Z`. For any other ref, the workflow makes no draft.

It also makes none if there already is a release or a draft for the tag, or if GitHub does not answer. It never changes either. To build a draft again, look at it, delete it but not the tag (`gh release delete rust-srec-vX.Y.Z`) and run the workflow again. A published release stays as it is; release a new version instead.

### Compare the files, then sign them

Go on only when each step succeeds. Use new, empty folders outside the repository.

1. Find the revision that you mean to release and the run that built it. The run must have succeeded, and its `headSha` must be the revision and its `headBranch` the tag.

   ```sh
   export GH_REPO=hua0512/rust-srec
   revision=$(git rev-parse 'rust-srec-vX.Y.Z^{commit}')
   gh run list --workflow release-rust-srec.yml --commit "$revision" --json databaseId,conclusion,event,headBranch,headSha
   ```

2. Check that there is a single draft and that the tag on GitHub is still on that revision:

   ```sh
   node rust-srec/desktop/scripts/release-draft.mjs check --release rust-srec-vX.Y.Z --revision "$revision"
   ```

3. Get the list that the run made of its files, `expected-files.txt`, and read it. It must have every file that this release should have. The log of the step "Create a draft to be signed" shows the same list.

   ```sh
   gh run download <databaseId> --name rust-srec-expected-files --dir <folder for the list>
   ```

4. Get the files of the draft and sign them. `sign` first compares them with the list and signs nothing if a name or a SHA-256 differs.

   ```sh
   gh release download rust-srec-vX.Y.Z --dir <folder>
   node rust-srec/desktop/scripts/release-checksums.mjs sign --dir <folder> --release rust-srec-vX.Y.Z --expected <folder for the list>/expected-files.txt --key <private key>
   ```

5. Add the two new files to the draft:

   ```sh
   gh release upload rust-srec-vX.Y.Z <folder>/SHA256SUMS <folder>/SHA256SUMS.sig
   ```

The list and the draft both come from GitHub. Comparing them finds files that were changed or lost after the build, but not a run or an account that someone else controls.

### Publish the draft

Check what users will get, in another empty folder, and once more the tag and the draft:

```sh
gh release download rust-srec-vX.Y.Z --dir <other folder> &&
node rust-srec/desktop/scripts/release-checksums.mjs verify --dir <other folder> --release rust-srec-vX.Y.Z &&
node rust-srec/desktop/scripts/release-draft.mjs check --release rust-srec-vX.Y.Z --revision "$revision" &&
gh release edit rust-srec-vX.Y.Z --draft=false --verify-tag
```

`verify` fails for another key or tag and for a file that is changed, missing or not in the list.
