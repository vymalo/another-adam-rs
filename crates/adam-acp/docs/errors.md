# Errors of `adam-acp`

`AcpError` (`#[non_exhaustive]`) implements `adam_error::Classify` ([`adam-error`](../../adam-error/README.md)).

| Variant | Class |
|---|---|
| `Exited`, `Timeout` | `Transient` |
| `AuthRequired` | `Unauthenticated` |
| `Config`, `Rpc` code `-32602` | `Invalid` |
| `Protocol` | `Corrupt` |
| `TurnInProgress`, `Closed` | `Rejected` |
| `Spawn`, any other `Rpc` | `Internal` |

`is_retryable()` holds only where a **fresh** agent process may succeed: a crashed agent (`Exited`) or a stalled
turn (`Timeout`). A missing binary, bad configuration and a protocol violation are not retryable. `Spawn` keeps
the OS error as `source` without repeating it in its message.
