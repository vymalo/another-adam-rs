# Batch, one run per batch (ADR 0098, slice D4) (2)

| Call | Request |
|---|---|
| `submit` | `POST /files`, `multipart/form-data`, `purpose=batch`, one line `{"custom_id": <job key>, "method": "POST", "url": "/v1/responses", "body": <the request>}`; then `POST /batches` with `input_file_id`, `endpoint`, `completion_window: "24h"` and `metadata.adam_custom_id` (the key, when it fits 512 characters). Never polls |
| `poll` | `GET /batches/{id}`. `validating`, `in_progress`, `finalizing`: `Pending`. `cancelling`, `cancelled`: `Cancelled`. `failed`: the batch refused, class `Invalid` (a code with `limit` in it: `RateLimited`). `completed`, `expired`: `GET /files/{output_file_id}/content`, then the error file, and the line of this batch (by `custom_id`) is read |
| the line | `status_code` 200: the response body, as a synchronous call's `ModelResponse` (`Done`). Another status: the class that status has for any call (429 `RateLimited`, 5xx `Transient`, 400 `Invalid`, 401 `Unauthenticated`). An `error` object: classed as an error inside a body is (`rate_limit` `RateLimited`, `invalid_request` `Invalid`, else `Transient`). Code `batch_expired`, or an `expired` batch with no line: **`JobPoll::Expired`** |
| `cancel` | `POST /batches/{id}/cancel`; a `409` (the batch already ended) is `Ok`; a `404` is `NotFound` |
