# Errors

Every library error enum implements `adam_error::Classify`: a variant says **what happened**, its `ErrorClass` says **what to do**. Retry loops, the A2A error a client sees and the process exit code decide from the class, never from a variant.

| Class | Retry | A2A error | Exit |
|---|---|---|---|
| `Transient`, `RateLimited`, `Conflict` | yes (backoff; `retry_after`; at once, bounded) | `-32603` backend temporarily unavailable | 69 |
| `Invalid` | no | `-32602` invalid params | 78 |
| `NotFound` | no | `-32001` task not found | 1 |
| `Rejected` | no | `-32602` (`-32002` for a cancel) | 1 |
| `Unauthenticated`, `Unsupported` | no | `-32603` internal error | 1 |
| `Corrupt`, `Internal` | no, and alert (`should_alert`) | `-32603` internal error | 70 |

Exit 69 is `EX_UNAVAILABLE`, 78 `EX_CONFIG`, 70 `EX_SOFTWARE`. The tree of enums and the exit codes: [Errors](../../reference/errors.md).
