# adam-model-openai: batch

ADR 0098, slice D12. `OpenAiCompatible::with_batch(BatchOptions)` (**off until called**; `MODEL_BATCH` on `MODEL_WIRE=chat`) makes the client a `ModelJobs` for `Bulk` calls.

1. One line `{custom_id, method: POST, url: /v1/chat/completions, body}`. The body is what a plain call builds, no `stream`.
2. `POST /files`, then `POST /batches` (`24h`), then poll.
3. The line is read from the output or error file by the chat parser (usage, tool calls, opaque members as a plain call's).

`serves()` then lists `Mechanism::Batch` on `Wire::Chat`: 24 h, 50,000 lines, 200 MB, 30 days. The flow is shared with the Responses wire in `adam_model_http::batch`. Mixed batches (several runs per file) stay on the Responses wire. `BatchOptions` is new public API, no break.

## Facts

- OpenAI's Batch API takes `/v1/chat/completions` lines (*verified 2026-12-03*).
- DeepInfra's `POST /v1/openai/batches` takes an `endpoint` of `/v1/chat/completions` that must match every line's `url` (*verified 2026-12-03*, <https://docs.deepinfra.com/batch/batch-endpoints>). Its `/files` upload is *unverified*.
- OpenRouter's and Together's batches are their own APIs and are not spoken.

Tests: `tests/batch.rs`, `tests/batch_conformance.rs` (`model_jobs_conformance!`).
