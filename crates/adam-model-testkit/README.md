# adam-model-testkit

The conformance suite for `adam_model::ModelClient` wires: one set of cases that every wire (chat
completions, Responses, Messages) passes against a local mock server.

## Where it sits

The **testkit** of the model port in [`adam-model`](../adam-model/README.md)
([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md),
slice W0; rule 2 of the agent guide: infrastructure is a trait with a testkit). A wire crate lists
it as a dev-dependency, says what its provider's answers look like, and gets the cases, so "passes
the testkit" means "does what the agent loop relies on", whatever the dialect. Today
[`adam-model-openai`](../adam-model-openai/README.md) and
[`adam-model-responses`](../adam-model-responses/README.md) and
[`adam-model-anthropic`](../adam-model-anthropic/README.md) run it (`tests/conformance.rs`).

## API at a glance

* `model_client_conformance!(make)` generates one `#[tokio::test]` per case. `make` is a path to a
  `fn() -> impl WireFixture`; the calling crate needs `tokio` with `macros` and `rt` as a
  dev-dependency.
* `WireFixture`: `client(base_url) -> DynModel` (the wire's client with a key, for the mock server's
  base URL), `endpoint_path()` (`/chat/completions`), `model()` (the alias the cases name, default
  `conformance-model`), `completion(&Answer) -> Reply` and `stream(&Answer) -> Reply` (the provider's
  answer in this dialect).
* `Answer`: what the provider answers, closed on purpose so a case added is an answer every wire must
  render: `Text { text, chunks, usage }`, `ToolCall { id, name, arguments, usage }`,
  `Refusal { text, usage }`.
* `Reply { status, content_type, body }`, `Reply::json(&Value)`, `Reply::sse(&[(Option<&str>, String)])`
  (an optional `event:` name, for the wires that have them).
* `cases::*`: the cases as plain async functions taking `&dyn WireFixture`.
* Re-exports: `serde_json` and `wiremock`, so a fixture needs no second version of either.

| Case | What it pins down |
|---|---|
| `a_text_answer` | the text, `FinishReason::Stop`, input and output tokens; one call, no retry |
| `a_streamed_text_answer_equals_the_complete_one` | the stream's pieces joined are the text; its `Finished` is the complete response (text, finish, usage) |
| `a_tool_call_survives_a_round_trip` | the call's id, name and arguments, `FinishReason::ToolCalls`; the second request carries the question, the call and its result |
| `a_streamed_tool_call_equals_the_complete_one` | a call whose arguments stream is the call a complete answer holds |
| `usage_says_the_cached_tokens` | `cached_input_tokens` is a part of `input_tokens`, complete and streamed |
| `a_refusal_is_its_text_and_a_content_filter_finish`, `a_streamed_refusal_...` | a refusal is the model's words with `FinishReason::ContentFilter`, not an error |
| `each_failing_status_has_its_class` | `429` (with `Retry-After`) rate limited, `500` and `503` transient and retryable, `401` unauthenticated, `400` invalid; by class, complete and streamed; the client never retries |
| `a_file_is_sent_by_id_or_refused_with_a_class` | a user message with a file named by id (`ContentPart::File`) is sent with its id (call and stream), or refused whole with class `Invalid`, no retry, no call and no id in the error: never dropped |
| `the_same_input_is_the_same_bytes` | a request built twice from one input is the same bytes (the cache's prefix rule, [ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md)) |

Still to come with the wires that need them: parallel calls, a reasoning round trip, an image in, the
signature header ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md) decision 1).

```rust,ignore
struct Chat;
impl adam_model_testkit::WireFixture for Chat { /* client, endpoint_path, completion, stream */ }
fn chat() -> Chat { Chat }
adam_model_testkit::model_client_conformance!(chat);
```

## The job port (ADR 0098, slice D3)

`model_jobs_conformance!(make)` generates one `#[tokio::test]` per case for an adapter of `adam_model::ModelJobs`. `make` is a
path to a `fn() -> impl JobsFixture`: `client() -> DynModel` (async; its `jobs()` must be `Some`, over a mock of the
provider), `model()`, `finish(&JobId, text)` (make the provider end a job, which only its side can do), and, provided, `urgency()` (the urgency the cases submit at: `Deferred`, `Bulk` for a batch) and `unknown_id()` (an id of the provider's shape it never issued: `resp_nobody`).

| Case | What it pins down |
|---|---|
| `a_submit_returns_before_the_job_ends` | a submit returns the provider's id without waiting for the answer |
| `a_job_is_pending_then_done_with_the_answer` | a poll is `Pending`, then `Done` with the text the provider ended it with |
| `an_unknown_job_is_not_found` | a poll and a cancel of an unknown id are class `NotFound` |
| `a_cancelled_job_polls_as_cancelled` | cancel, then poll, is `Cancelled` |
| `cancel_is_idempotent` | a second cancel is `Ok` |
| `a_job_is_found_by_its_key_when_the_client_says_it_can` | `find` returns the submitted job when `serves` says `lookup_by_key`, and nothing otherwise or for another key |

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

[`adam-model`](../adam-model/README.md),
[`adam-model-http`](../adam-model-http/README.md),
[`adam-model-openai`](../adam-model-openai/README.md),
[`adam-notify-testkit`](../adam-notify-testkit/README.md) (the same shape for `Notifier`).
