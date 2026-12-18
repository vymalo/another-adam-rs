# Background mode (ADR 0098, slice D2) (3)

| Call | What is sent |
|---|---|
| `complete`, `2h` or `8h` | `POST /responses` with `background: true` and `background_options.completion_window`, **no `stream`**, still `store: false` and never chained; then `GET /responses/{id}` after 2 s, doubling to 60 s (`Polling`), while `queued` or `in_progress`. A retryable poll failure is tried again (3 in a row) |
| `complete`, `soonest` | the same, polled too |
| `stream`, `2h` or `8h` | the same as `complete`: one `Finished`, no deltas (these windows cannot stream) |
| `stream`, `soonest` | `stream: true`; a cut stream (transport, silence, an end with no terminal event) resumes with `GET /responses/{id}?stream=true&starting_after={last sequence_number}` (3 times), through the same assembler, so the pieces come once |
| the deadline (window plus 10 minutes; 1 hour for `soonest`), a poll that keeps failing, **a dropped future or stream** | `POST /responses/{id}/cancel` (the answer is logged, never raised) |
