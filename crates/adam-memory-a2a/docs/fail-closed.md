# adam-memory-a2a: failing closed

A failed pass answers `Err` (`PassError::Adapter { class, .. }` or `Memory`), so the caller keeps its watermark. Nothing is written in any row.

| What happened | Class |
|---|---|
| no URL or token, a URL not https (or loopback http), credentials in the URL | `Delegate::new` refuses (`ConfigError`, `Invalid`) |
| the card cannot be read, the connection fails, the delegate is down | `Transient` |
| the card lacks `promotion/v1` | `Unsupported` |
| the token is refused (401 or 403 on the card, JSON-RPC `-32000`) | `Unauthenticated` |
| the task fails or is cancelled | `Transient` |
| the task is rejected, or asks for input or authorization | `Rejected` (the task is cancelled) |
| no answer within `Delegate::timeout` (10 minutes) | `Transient` (task cancelled, best effort) |
| an invalid answer: wrong schema or pass id, an unsent id, a repeat, an unknown decision or field, a blank or over-long reason, a suggestion on a rejection, not one artifact of one `DataPart` | `Invalid` |
| L2 is unreachable | the memory error's |

A candidate the answer omits is `Deferral::NoVerdict`. A delegate's `defer` is `Deferral::Delegate`. Candidates past 64, or past 256 KiB of request, wait for the next pass (`NoVerdict`).
