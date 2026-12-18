# What is in it

A library error enum says **what happened** in its variants; [`ErrorClass`] says **what to do**
about it. Retry loops, HTTP or A2A status mapping and process exit codes all decide from the
class, never from a variant, so adding a variant costs one class decision and `#[non_exhaustive]`
costs nothing downstream.

## What is in it

| Item | Purpose |
|---|---|
| `ErrorClass` | The ten classes below. `#[non_exhaustive]`, `Copy`. |
| `Classify` | `class()` (required), `retry_after()` (optional), `is_retryable()` (derived from the class, never hand-written). |
| `BoxError` | `Box<dyn Error + Send + Sync + 'static>`: how an adapter keeps a foreign (driver, SDK) error as a `#[source]` without naming its type in a trait signature. |
| `report(&dyn Error)` | `"a: b: c"`, the error and its whole source chain on one line. The only sanctioned way to flatten a chain. |

## The classes
