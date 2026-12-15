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
