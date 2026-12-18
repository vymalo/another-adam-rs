# adam-model-anthropic: Message Batches

After `with_message_batches()`, `serves` adds `Mechanism::Batch` (urgency `Bulk`): window 24 h, at most 100,000 requests or 256 MB, Anthropic wire only, retention `Days(29)`. There is **no lookup by key** (the API cannot list batches by `custom_id`), so `find` answers `None` and a submit made twice makes two batches. `jobs()` returns the client (ADR 0098 slice D5). A call is **one request in one batch**. Nothing waits here.

| Job port | Request |
|---|---|
| `submit(key, req)` | `POST {base}/messages/batches` with `{"requests": [{"custom_id", "params"}]}`. `params` is a normal call's body without `stream`. `custom_id` is `adam-` and 48 hex digits of the SHA-256 of the key (the API takes 1 to 64 of `[A-Za-z0-9_-]`). Returns the batch `id` |
| `poll(id)` | `GET .../batches/{id}`. `in_progress` and `canceling` are `Pending`. `ended` reads `.../results` (one JSON line) |
| the line | `succeeded`: the normal parser reads the `message`. `errored`: classed from `result.error`'s type. `canceled`: `Cancelled`. `expired`: `JobPoll::Expired`, no error |
| `cancel(id)` | `POST .../batches/{id}/cancel`. If the API refuses (a batch that ended), the batch is read once and `ended` or `canceling` is `Ok` |

An id is checked (letters, digits, `_`, `-`, at most 128) before a request. A bad id, or a `404`, is `NotFound`. Cached tokens are recorded when present, **never required**. The 50% discount is not in the usage. `CacheTtl::OneHour` hits better, as a batch is slow.
