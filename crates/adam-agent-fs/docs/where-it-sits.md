# Where it sits

The **files half of the authoring layer** (slices S4 and S5). It is a leaf: `serde`, `serde_json`,
[`serde-saphyr`](https://crates.io/crates/serde-saphyr) (YAML 1.2, deserialize only), `sha2`, `url`,
`thiserror` and [`adam-error`](../../adam-error/README.md). No async, no `tokio`, no adam runtime
crate, and it never expands `${VAR}` or reads a secret. The binding to `LlmAgent` ([`adam-assembly`](../../adam-assembly/README.md), S6)
builds on it; the MCP client (S11) is not here yet.

`ManifestSource` is the seam between where the files are and what they mean. `Dir` reads a
directory; `EmbeddedPackage` (the static manifest `build.rs` generates, see
[Embedding at build time](the-urgency-key-adr-0098-slice-d10.md#embedding-at-build-time)) is the second implementation, and a remote one
can sit next to them.
Its signature has only manifest types and diagnostics: no `walkdir`, `notify` or `std::fs` type.
Directory walking uses `std::fs`, so there is no `walkdir` dependency either.
