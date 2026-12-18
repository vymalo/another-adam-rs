# Features

| Feature | Default | Adds |
|---|---|---|
| `supervisor` | yes | `Host`, `Health`, `HostError`. Brings `tokio` (`rt`, `sync`, `time`), `tokio-util` and `tracing` |
| `clap` | no | `Role` and `Placement` implement `clap::ValueEnum` (`--role control-plane`, `--placement a2a-only`) |
| `serde` | no | `Role` and `Placement` implement `Serialize` and `Deserialize` as `"control-plane"`, `"a2a-only"` |

Future work: a `runtime` feature with the `adam-runtime` worker as a ready-made worker
component.

## Errors

Both enums follow the repo rules ([`adam-error`](../../adam-error/README.md)): `HostError` is
`#[non_exhaustive]` with a `Classify` impl. Every variant is `Internal`: a failed component is
a bug or a lost dependency, and the process should exit and be restarted. `ParseRoleError` and `ParsePlacementError` are
`Invalid`: it is bad configuration, and it never succeeds. Print a `HostError` with
`adam_error::report`, which adds the cause (`component `dispatcher` stopped: connection reset`).
