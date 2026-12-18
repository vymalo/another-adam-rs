# Retry

The runtime retries a transition that fails with a `Transient` `AgentError` (class `Transient`, `RateLimited` or `Conflict`). It uses exponential backoff (`RetryPolicy`) and waits at least `retry_after()` (a provider's `Retry-After`, capped at 24 hours).

- The policy is the step's own when the error carries one (`AgentError::with_retry`, `Ctx::step_retrying`; ADR 0061), else
  the runtime's. A policy retries only the classes it lists (`retry_on`, all three by default); an error of another class
  fails the run at once.
- Failures are counted per step key, under a ceiling of 100 consecutive failures. Messages name the key
  (``gave up after 3 attempts of `fetch` ``). See the
  [adam-runtime README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#retries-per-step).
- A store error while stepping is decided by class. `Corrupt` and `Invalid` fail the run; everything else leaves the run to its lease and is logged with its class.
