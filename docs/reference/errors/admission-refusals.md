# Admission refusals

A resource budget (ADR 0065) refuses an ask with `adam_budget::Refused`, which implements `Classify` and adds **no class**:

| Refusal | Class | What happens |
|---|---|---|
| `Busy { pool, retry_after }`, `TokensPerMinute { retry_after }` | `RateLimited` | the run waits a short queue, then parks until `retry_after` (as at `max(backoff, retry_after)`, ADR 0061); never a failed run |
| `DiskFull { used, limit }` | `Rejected` | the person is asked to free space or raise the limit |
| `TooLarge { what, asked, limit }` | `Invalid` | refused, naming the limit and its value: the same ask never fits |

- A model call whose seat is refused is `ModelError::RateLimited` with the refusal's `retry_after`, so the loop's park
  handles it. A request over the whole token rate is `ModelError::InvalidRequest`.
- A tool call is never refused: it waits up to a minute, then runs with a warning (ADR 0065 decision 4).
- A command's `Pool::Processes` seat is refused as `Busy` after a minute: `commands::run_error` makes it a retryable
  `RateLimited` tool error for the step's retry policy.
- A command the OS stops for memory, CPU time or file size is **not an error**: `ShellOutcome::stopped` is set and the
  result says `stopped: memory limit 2 GB`. `adam_workspace::ConfineError` (`Unsupported`, `Invalid`) means a command that
  could not be limited and was not started.
