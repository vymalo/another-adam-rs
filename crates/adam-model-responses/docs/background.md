# adam-model-responses: background mode

ADR 0098, slice D2. Until `.with_background_window(..)`, `serves` lists only the stream. It then adds `Background` (Responses wire only) with the window (`2h`, `8h`, none for `soonest`) and `Retention::Temporary`, which `MODEL_URGENCY_RETENTION=forbid` skips. `Deferred` is served this way, `Bulk` is `Unsupported`. `MODEL_BACKGROUND_WINDOW` (`off` default, `soonest`, `2h`, `8h`) turns it on, only for `MODEL_WIRE=responses`.

| Call | What is sent |
|---|---|
| `complete`, any window | `POST /responses` with `background: true` and `background_options.completion_window`, **no `stream`**, `store: false`, never chained. Then `GET /responses/{id}` after 2 s, doubling to 60 s (`Polling`), while `queued` or `in_progress`. A retryable poll failure is retried (3 in a row) |
| `stream`, `2h` or `8h` | as `complete`: one `Finished`, no deltas (these windows cannot stream) |
| `stream`, `soonest` | `stream: true`. A cut stream resumes with `GET /responses/{id}?stream=true&starting_after={last sequence_number}` (3 times) through the same assembler |
| deadline (window plus 10 minutes; 1 hour for `soonest`), a poll that keeps failing, **a dropped future or stream** | `POST /responses/{id}/cancel`. The answer is logged, never raised |

`failed` is classed by its `code`, `cancelled` is `Transient`, `incomplete` is a finish reason. An id is checked (`[A-Za-z0-9_-]`) before a path. The wait is **in process**: a crash loses the poll, and a drop cancels the job. As jobs: [background jobs](background-jobs.md).
