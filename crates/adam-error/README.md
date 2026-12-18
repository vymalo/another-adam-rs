# adam-error

The error classes every adam-rs crate shares. A leaf crate: no I/O, async or dependencies.

A variant says **what happened**; [`ErrorClass`] says **what to do**. Retries, A2A status and exit codes decide from the class.

- `Classify`: `class()` is required. `retry_after()` is optional. `is_retryable()` derives from the class.
- `BoxError`: a foreign error kept as a `#[source]`.
- `report(&dyn Error)`: `"a: b: c"`, the whole source chain on one line.

## Classes

| Class | Meaning | Retry | A2A error |
|---|---|---|---|
| `Transient` | may work later | backoff | unavailable |
| `RateLimited` | slow down | after `retry_after()` | unavailable |
| `Conflict` | lost a race | at once | unavailable |
| `Invalid` | wrong input | no | `invalid_params` |
| `NotFound` | absent or invisible | no | `task_not_found` |
| `Rejected` | state forbids it | no | `invalid_params`, cancel: `task_not_cancelable` |
| `Unauthenticated` | credentials refused | no | internal |
| `Unsupported` | peer lacks it | no | internal |
| `Corrupt` | data is broken | no | internal |
| `Internal` | a bug | no | internal |

`should_alert()`: `Corrupt` and `Internal`.

## Rules for an error enum

- `#[derive(Debug, thiserror::Error)] #[non_exhaustive]` and `impl Classify`.
- A message names its own layer, never its `#[source]`: `report()` prints that.
- Foreign error: `#[source] BoxError`. Workspace error: `#[from]`.
- Test `Classify` with an exhaustive `match`.
- Flatten only at a trust boundary: journal, response, log.

Exit codes: 78 config, 69 transient at boot, 71 OS, 70 internal, else 1.
