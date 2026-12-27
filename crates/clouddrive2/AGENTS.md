# clouddrive2 AGENTS.md

Applies to `crates/clouddrive2`, the CloudDrive2 client. The [library crate rules](../AGENTS.md) apply too.

- Speaks CloudDrive2's gRPC API as gRPC-Web over the caller's HTTP/1.1 `reqwest::Client`, with `prost` messages; no `tonic`. It knows nothing about rust-srec.
- `proto/clouddrive.proto` is a trimmed copy of the official schema (source and version in its header). Copy message blocks verbatim from the official file, except `CloudDriveFile`, which keeps a trimmed set of fields. Then [regenerate](../../CONTRIBUTING.md#common-commands-repo-root) the tracked `src/proto/clouddrive.rs`.
- `fake.rs` is the scripted fake server, public behind the `fake-server` feature for other crates' tests. Extend it rather than writing another fake.
- Never log, format or return the API token; `Client`'s `Debug` redacts it.
