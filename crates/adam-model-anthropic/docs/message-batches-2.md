# Message Batches (2)

| Job port | Request |
|---|---|
| `submit(key, req)` | `POST {base}/messages/batches` with `{"requests": [{"custom_id", "params"}]}`; `params` is the body a normal call builds (no `stream`); `custom_id` is `adam-` and 48 hex digits of the SHA-256 of the key (the API takes 1 to 64 of `[A-Za-z0-9_-]`, a key holds `/` and `:`); returns the batch's `id` |
| `poll(id)` | `GET .../batches/{id}`: `in_progress` and `canceling` are `Pending`; `ended` reads `GET .../batches/{id}/results` (JSON lines, one request, so one line) |
| the line | `succeeded`: the `message`, parsed by the parser of a normal answer (`thinking` blocks with their `signature`, `redacted_thinking` and the usage as they come); `errored`: classed from `result.error`'s type as an `error` event is; `canceled`: `Cancelled`; `expired`: `JobPoll::Expired` (not an error: the run submits again one level more immediate) |
| `cancel(id)` | `POST .../batches/{id}/cancel`; if the API refuses it (a batch that ended), the batch is read once and `ended` or `canceling` is `Ok` |
