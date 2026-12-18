# Journal size (2)

`cargo test -p adam-model-responses`: `tests/background.rs` (background mode against a mock), `tests/conformance.rs` and
`tests/jobs_conformance.rs` (shared suites), `tests/batch.rs` (OpenAI Batch: flow, statuses, expiry, cancel, request signature), `tests/batch_conformance.rs` (the job suite against a mock of files and batches,
also with mixing), `tests/mixed.rs` (mixed batches), `tests/wire.rs` (the first request, replayed items, stream failures, images, the journal bound), `tests/chain.rs` (chained turns, recovery) and unit tests of the client. No network.
`tests/wiremock_compose.rs` is the client against the `mock-openai` WireMock of `compose.yaml` (answers streamed or
not, the error scenarios) and every scripted model (`mock-coder`, `mock-assistant`, `mock-researcher`, `mock-painter`)
played as a completion and as a stream, which must say the same. It
passes without doing anything unless `ADAM_TEST_MOCK_OPENAI_URL` is set (the mock's root, no `/v1`; CI sets it). `tests/live.rs` makes
one real tool round trip when `ADAM_TEST_OPENAI_BASE_URL` and `ADAM_TEST_OPENAI_API_KEY` are set,
else passes doing nothing; it has **not been run** and the nightly workflow does not run it.
