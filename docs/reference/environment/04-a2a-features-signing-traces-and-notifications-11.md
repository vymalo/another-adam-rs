# Optional a2a features, signing, traces and notifications (11)

`adam-egress` and `adam-git-sandbox` link **no TLS provider** (they take `adam-otel` with `default-features = false`),
so their exporter speaks plain `http` — an in-cluster collector. Exporting to an `https` collector from either
needs the `aws-lc` feature on its `adam-otel` dependency, which adds `reqwest`/`rustls`/`aws-lc` to a small binary.

## Cross-process notifications (`adam-notify-postgres`)

`adam-coder`, in every role (`all`, `control-plane`, `worker`): the `notify` component. Both binaries'
shared configuration parses the variable, so a bad value is exit 78 in either; `adam-agent` runs no
`notify` component, so the value has no effect there. It also has no effect on a store without a
cross-process listener: SQLite's notifier is always in-process, and MongoDB has none. Source:
`crates/adam-notify-postgres/src/lib.rs`, [the crate README](../../../crates/adam-notify-postgres/README.md).
