# What is in it (2)

| Class | Meaning | Retry | Alert | A2A error (adam-a2a) |
|---|---|---|---|---|
| `Transient` | May succeed later: network, 5xx, timeout, pool, crashed child | yes, with backoff | no | `internal("backend temporarily unavailable")` |
| `RateLimited` | Slow down; honour `retry_after()` | yes, after `max(backoff, retry_after)` | no | `internal("backend temporarily unavailable")` |
| `Conflict` | Lost an optimistic-concurrency race: re-read, retry | yes, at once (bounded) | no | `internal("backend temporarily unavailable")` |
| `Invalid` | The input is wrong; the same input never succeeds | no | no | `invalid_params` |
| `NotFound` | Absent, or invisible to this caller | no | no | `task_not_found` |
| `Rejected` | Valid input, but the target's state forbids it (finished, busy, exists) | no | no | `invalid_params`, or `task_not_cancelable` for a cancel |
| `Unauthenticated` | Credentials missing or refused | no | no | `internal("internal error")` |
| `Unsupported` | The peer does not offer this operation | no | no | `internal("internal error")` |
| `Corrupt` | Stored or received data breaks an invariant | no | **yes** | `internal("internal error")` |
| `Internal` | A bug, or unclassified | no | **yes** | `internal("internal error")` |
