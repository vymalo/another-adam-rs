# Features and environment

`MockJobs` of `adam-model` passes it (`tests/mock_jobs.rs`, with and without a lookup by key), and so does the Responses
client (`adam-model-responses/tests/jobs_conformance.rs`). The cases are also functions in `job_cases`.

## Features and environment

None. No database, no network, no variable: every case starts its own mock server, so cases run in
parallel.

## Tests

The suite is tested by the wires that run it: `adam-model-openai`'s `tests/conformance.rs` is green on
chat completions, and a fixture that answers a refusal with `finish_reason: stop` turns both refusal
cases red (checked by hand when the crate was written, 2026-11-29).

## See also

[`adam-model`](../../adam-model/README.md),
[`adam-model-http`](../../adam-model-http/README.md),
[`adam-model-openai`](../../adam-model-openai/README.md),
[`adam-notify-testkit`](../../adam-notify-testkit/README.md) (the same shape for `Notifier`).
