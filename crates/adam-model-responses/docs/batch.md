# adam-model-responses: batch, one run per batch

ADR 0098, slice D4. `.with_batch(BatchOptions::default())` turns on OpenAI Batch: `serves` lists `Batch` (24 h, 50,000 requests, 200 MB, `Days(30)`, **no lookup by key**) and `jobs()` is `Some`. The job id is `batch:<batch id>`. `complete` and `stream` for `Bulk` stay `Unsupported`, as does a submit for a mechanism that is off.

| Call | Request |
|---|---|
| `submit` | `POST /files` (multipart, `purpose=batch`) with one line `{custom_id: <job key>, method, url: "/v1/responses", body}`. Then `POST /batches` (`input_file_id`, `completion_window: "24h"`, `metadata.adam_custom_id` if the key fits 512 characters). Never polls |
| `poll` | `GET /batches/{id}`. `validating`, `in_progress`, `finalizing`: `Pending`. `cancelled`: `Cancelled`. `failed`: `Invalid` (code with `limit`: `RateLimited`). `completed`, `expired`: read the output and error files, find the line by `custom_id` |
| the line | `status_code` 200: the `ModelResponse`. Other status: its usual class (429 `RateLimited`, 5xx `Transient`, 400 `Invalid`, 401 `Unauthenticated`). An `error` object: `rate_limit` `RateLimited`, `invalid_request` `Invalid`, else `Transient`. `batch_expired`, or `expired` with no line: **`JobPoll::Expired`** |
| `cancel` | `POST /batches/{id}/cancel`. `409` (ended) is `Ok`, `404` `NotFound` |

`Expired` is no error: the run resubmits one level more immediate. Every request goes through `request_at`, so credentials see each one bound to the run (`JobScope`). See [the agent page](../../../.agents/docs/reference/openai-batch.md).
