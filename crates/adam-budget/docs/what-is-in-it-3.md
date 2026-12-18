# What is in it (3)

| `Permit` | A share of a pool, **released when it is dropped**, so a cancelled, failed or panicking holder frees it. A permit is never released twice. |
| `Refused` | Why an ask got no permit, with the class a caller reacts to through `Classify`: `Busy`/`TokensPerMinute` are `RateLimited` (park the run and ask again at `retry_after`), `DiskFull` is `Rejected` (ask the person), `TooLarge` is `Invalid` (the same ask never fits). No new `ErrorClass`. |
| `Budget::ceiling(Pool)` | The pool's ceiling as a report reads it: `Limit::Unlimited` for a field the budget leaves at `Budget::UNLIMITED`'s value, `Limit::AtMost(n)` otherwise. `Budget::limit(Pool)` stays the numeric ceiling a semaphore needs. |
| `Limit` | A pool's ceiling in a report: `Unlimited`, or `AtMost(u64)`. **An absent limit is not a limit of zero**: `AtMost(0)` is a pool a deployment closed on purpose. `at_most()`, `is_unlimited()`, `Display` (`unlimited`). |
