# Tests

*Unverified*: what a cancel of a batch that already ended answers (the reference does not say; the client
accepts a refusal when the batch then reads `ended` or `canceling`); that `results_url` is always
`.../batches/{id}/results` (the client builds that URL itself and never follows the one it is given); that a
gateway passes the batches endpoints; the wording of a context overflow (the client matches `prompt is too long`); that a
gateway forwards `thinking`, `output_config`, `cache_control` and `defer_loading` unchanged
(Envoy AI Gateway serves Messages under `/anthropic/v1/messages`; the base URL says it); that a call
to a deferred tool in a history rendered **without** its raw blocks (another binding) is accepted
without a `tool_reference` before it; the cache effect on the live API (slice W7 measures it).

## Tests

`cargo nextest run -p adam-model-anthropic`: the shared suite (`tests/conformance.rs`) and the
cases of this wire (`tests/wire.rs`), the batch cases (`tests/batch.rs`) and the job suite over a stateful
mock of the batches endpoints (`tests/jobs_conformance.rs`), all against a local mock server; no key, no network.
