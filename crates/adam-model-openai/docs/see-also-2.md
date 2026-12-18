# See also (2)

`OpenAiCompatible::with_batch(BatchOptions)` (**off until called**; `MODEL_BATCH` on `MODEL_WIRE=chat`) makes the client a
`ModelJobs` for `Bulk` calls: one line `{custom_id, method: POST, url: /v1/chat/completions, body}` (the body a plain call
builds, no `stream`), `POST /files`, `POST /batches` (`24h`), poll, then the line from the output or error file, read by the
chat parser (usage, tool calls, opaque members as a plain call's). The flow is shared with the Responses wire in
`adam_model_http::batch`. `serves()` then lists `Mechanism::Batch` on `Wire::Chat` (24 h, 50,000 lines, 200 MB, 30 days).
Mixed batches (several runs per file) stay on the Responses wire. Facts: OpenAI's Batch API takes `/v1/chat/completions`
lines (*verified 2026-12-03*); DeepInfra's `POST /v1/openai/batches` takes `endpoint` `/v1/chat/completions` that must match
every line's `url` (*verified 2026-12-03*, <https://docs.deepinfra.com/batch/batch-endpoints>); its `/files` upload is *unverified*.
OpenRouter's and Together's batches are their own APIs and are not spoken. A new public type: `BatchOptions`, no break.
Tests: `tests/batch.rs`, `tests/batch_conformance.rs` (`model_jobs_conformance!`).
