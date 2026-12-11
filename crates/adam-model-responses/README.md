# adam-model-responses

An `adam_model::ModelClient` for the OpenAI **Responses API**: `POST {base_url}/responses`, with
streaming and function tools, **chained** (`store: true`, `previous_response_id`), with the
encrypted reasoning of a turn kept and sent back to the model that made it.

A request with tools says `parallel_tool_calls: true`, one without says nothing; a `with_extra_body` member of that name wins.

## Where it sits

An **adapter** of the model port in [`adam-model`](../adam-model/README.md), and the **responses
wire** of [ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)
(slice W2). It owns the request body, the reading of a response object and of its stream events
(`src/wire.rs`); the HTTP, the credentials asked for each call, the `401` retry, the status mapping,
the SSE framing and its caps, and the CA roots are [`adam-model-http`](../adam-model-http/README.md).
The suite every wire passes, `model_client_conformance!` ([`adam-model-testkit`](../adam-model-testkit/README.md)),
runs over this client in `tests/conformance.rs`. Its sibling for the older protocol is
[`adam-model-openai`](../adam-model-openai/README.md).

**The default wire of the binaries.** `adam-service`'s `ModelConfig::client` builds this client unless
`MODEL_WIRE=chat` (ADR 0097, slice W6); it is breaking for a gateway that speaks Chat Completions only. A host
that embeds adam can use it directly.

## API at a glance

| Item | What |
|---|---|
| `ResponsesConfig` | `base_url` (with `/v1`; `/responses` is appended), `api_key: SecretString`, `timeout`, `extra_headers`; `ResponsesConfig::new(base_url, api_key)` |
| `ResponsesClient::new(config)` | the client; `Debug` shows the gateway by scheme and host only and never a key or a header value |
| `.with_credentials(DynCredentials)` | the headers of every call come from this provider instead of the key (ADR 0058); request signing (ADR 0086) is one |
| `.with_extra_body(map)` | members merged into every request; `model`, `input`, `instructions`, `tools`, `tool_choice`, `stream`, `store`, `include` and `previous_response_id` are refused (`ReservedBodyKey`). `prompt_cache_retention` goes here |
| `.with_prompt_cache_key(bool)` | send `ModelRequest::prompt_cache_key` as `prompt_cache_key`; off by default (slice W7 decides from a measurement) |
| `.with_reasoning_summary(Option<ReasoningSummary>)` | ask for `reasoning.summary` (`auto`, `concise`, `detailed`): what a person reads of the reasoning; off by default |
| `.with_profiles(ModelProfiles)`, `.with_context_window(alias, n)`, `.with_input_modalities(alias, m)` | what `ModelClient::profile`, `context_window` and `input_modalities` answer (ADR 0063, 0088) |
| `.with_extra_roots(&ExtraRoots)` | `MODEL_CA_FILE` roots, beside the defaults |
| `.with_batch(BatchOptions)`, `.batch_options()` | OpenAI Batch for a `ModelRequest::urgency` of `Bulk` (below), **off until called**; `BatchOptions::default()` posts to `/v1/responses` |
| `.with_mixed_batches(MixOptions)`, `verify_upload` | several runs' `Bulk` calls in one batch, **off until called** (*Mixed batches*, below); `verify_upload` is a verifier's first check of such an upload |
| `.with_background_window(BackgroundWindow)`, `.with_polling(Polling)` | background mode for a `ModelRequest::urgency` of `Deferred` (below), **off until the window is given** (`Soonest`, `TwoHours`, `EightHours`), and the poll backoff, deadline and retries. `.background_window()` reads it |
| `PROVIDER` | `"openai"`: the vendor, as the chat client says it |
| `ResponsesConfigError` | `= adam_model_http::HttpConfigError` |

```rust
use std::sync::Arc;
use adam_model::DynModel;
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use secrecy::SecretString;

let model: DynModel = Arc::new(ResponsesClient::new(ResponsesConfig::new(
    "https://gateway.example.com/v1",
    SecretString::from("sk-..."),
))?);
```

## What goes on the wire

| adam | Responses |
|---|---|
| `system` | `instructions` |
| `Message::User` | `{"role":"user","content": "<text>"}`, or `content: [input_text, input_image]` with an image (a `data:` URL; no `detail`) |
| `Message::Assistant` of this binding | the turn's **raw items**, in order (`reasoning` with `encrypted_content`, `message`, `function_call`) |
| `Message::Assistant`, any other binding | `{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}` and one `function_call` (`call_id`, `name`, `arguments` text) per call; the reasoning is not sent |
| `Message::WordsAdded` | `{"type":"message","role":"developer","content":[{"type":"input_text","text"}]}` at its place (a `user` message for a model whose profile does not say `additionalTools: true`, as on chat: llama.cpp makes a developer message `system`, and a template refuses one that is not first): `instructions` keeps the bytes of the first call and the cache of the whole input holds (ADR 0097, W3b) |
| `ContentPart::File` | `input_image` with a `file_id` for an image type, else `input_file` with a `file_id` and a cleaned `filename`; a gateway code `input_file_*` is class `Invalid`, not retried. [Message parts](../../docs/reference/message-parts.md) |
| `Message::Tool` | `function_call_output` (`call_id`, `output`: the text, or `[input_text, input_image...]` when the tool returned images); `is_error` has no counterpart and is not sent |
| `tools` | `{"type":"function","name","description","parameters","strict":false}`; `strict` is written because omitting it makes Responses try to turn the schema strict |
| `tool_choice` | `auto`, `none`, `required`, `{"type":"function","name"}`, and `ToolChoice::Allowed(names)` as `{"type":"allowed_tools","mode":"auto","tools":[{"type":"function","name"}]}` (*verified 2026-11-29*, function-calling guide): the tier narrows the choice and `tools` stays whole. A `Message::ToolsAdded` is an `{"type":"additional_tools","role":"developer","tools":[...]}` input item at its place **only for a model whose profile says `additionalTools: true`**; for any other the loop puts the tool in the array and the record sends nothing (an endpoint that does not know the item refuses the request) (*verified 2026-11-29*, tool-search guide) |
| `max_output_tokens`, `temperature`, `top_p`, `metadata` | the members of the same name |
| `reasoning_effort` | `reasoning.effort` whenever the request has a level; a profile's chat-only `reasoningWire` is **ignored** here |
| always | `include: ["reasoning.encrypted_content"]`, `stream: true` when streaming; `store: true` (*Chained conversations*), `store: false` for background, batch and `with_chaining(false)` |

## Chained conversations

A request sends only the items after the last turn the provider holds, with its `previous_response_id`,
while the history still matches it (`ProviderTurn::response`); a provider that forgot the response gets
the whole history once. A response saying `"store": false` is no chaining point.

The client trusts a chain only while the provider echoes it: a chained call's answer must carry the
`previous_response_id` that was sent. A gateway that answers `200` and ignores the id gives the model the new
input alone. When the echo is missing, the client drops that answer, logs one warning, sends the call again
in full (`store: false`), and chains no more, clones included. That OpenAI's API always echoes the id is
*unverified*.
Rules, recovery, signed prompts: [Chained responses](../../docs/reference/chained-responses.md).

The binding of a turn is **model alias, wire and endpoint**. The endpoint id is `responses:` and a
fingerprint of the base URL (the chat wire's is `openai:`), so one URL on two wires is two bindings.
The items of a turn are kept in `ProviderTurn::items` (stamped by the client), the call's own item
id in `ToolCall::opaque` as `item_id`, and they go back only to the same binding; on any other the
request is rendered from the neutral fields, so a switch loses the reasoning and nothing else.

What comes back: the text of the `output_text` parts, a `refusal` part as text with
`FinishReason::ContentFilter`, `function_call` items as calls (arguments that are not JSON become
`ToolCall::invalid_arguments`, as on the chat wire), `reasoning` summaries as
`ModelResponse::reasoning` (not in the history). `status: incomplete` is `Length`
(`max_output_tokens`), `ContentFilter` (`content_filter`) or `Other(reason)`. Usage is
`input_tokens`, `output_tokens`, `input_tokens_details.cached_tokens` and `cache_write_tokens`,
`output_tokens_details.reasoning_tokens`.

A stream is read by its events (`response.output_item.added`/`done`, `response.output_text.delta`,
`response.refusal.delta`, `response.function_call_arguments.delta`/`done`,
`response.reasoning_summary_text.delta`); the terminal object of `response.completed` or
`response.incomplete` is the truth and what `Finished` holds, so a stream and a complete answer are
the same response. A tool call is announced (`ToolCallComplete`) once its arguments parse as an
object. `response.failed` and `error` end the stream with an error classed from the `code`
(`context_length_exceeded`, `rate_limit*`, `invalid_*` are the request's; the rest transient).
A stream that ends with no terminal event is transient.

## Background mode (ADR 0098, slice D2)

`ModelClient::serves` lists the stream only, as before D2, until `.with_background_window(..)` adds `Background` on the
Responses wire only (the chat client declares none), with the window (`2h` or `8h`; none for `soonest`) and
`Retention::Temporary`, so `adam_model::resolve` can choose it and `MODEL_URGENCY_RETENTION=forbid` skips it.
A request with `urgency: Deferred` is then served so; `Bulk` is refused with class `Unsupported`. A deployment turns it on with
`MODEL_BACKGROUND_WINDOW` (`off`, the default, `soonest`, `2h` or `8h`; `adam-service` calls `.with_background_window(..)` in
`ModelConfig::client`, only on `MODEL_WIRE=responses`), and nothing else does: without the setting no call is deferred.

| Call | What is sent |
|---|---|
| `complete`, `2h` or `8h` | `POST /responses` with `background: true` and `background_options.completion_window`, **no `stream`**, still `store: false` and never chained; then `GET /responses/{id}` after 2 s, doubling to 60 s (`Polling`), while `queued` or `in_progress`. A retryable poll failure is tried again (3 in a row) |
| `complete`, `soonest` | the same, polled too |
| `stream`, `2h` or `8h` | the same as `complete`: one `Finished`, no deltas (these windows cannot stream) |
| `stream`, `soonest` | `stream: true`; a cut stream (transport, silence, an end with no terminal event) resumes with `GET /responses/{id}?stream=true&starting_after={last sequence_number}` (3 times), through the same assembler, so the pieces come once |
| the deadline (window plus 10 minutes; 1 hour for `soonest`), a poll that keeps failing, **a dropped future or stream** | `POST /responses/{id}/cancel` (the answer is logged, never raised) |

`failed` is classed by its error `code` as in a stream; `cancelled` is `Transient`; `incomplete` is a
finish reason. The id the provider gives is checked (`[A-Za-z0-9_-]`) before it goes in a path. `background`
and `background_options` join the members an extra body may not set. Every call (create, poll, resume,
cancel) goes through `HttpEndpoint::request`, so the credentials apply to each (the person's pair, when the run has one).

For a caller that stays, the wait is **in process**: a crash loses the poll, and a drop cancels the job.

### As jobs (slice D3)

With `.with_background_window(..)` the client also implements `adam_model::ModelJobs` (`ModelClient::jobs()` is `Some`
only then), so a run can park on the response instead: `submit` is the create (`background: true`, **plus the header
`Idempotency-Key: <run>/model:<turn>`**) and returns the response id; `poll` is one `GET /responses/{id}` (`queued` and
`in_progress` are pending, `cancelled` is `Cancelled`, `failed` is the classed error, a `404` is `NotFound`); `cancel` is
`POST /responses/{id}/cancel`. No waiting loop, and a dropped future cancels nothing. `serves` does **not** claim a lookup
by key (`find` finds nothing), so a submit whose answer was lost may make one duplicate response; the run logs it. That
`POST /responses` honours `Idempotency-Key` is *unverified* (2026-12-03). The run's side is in
[`adam-llm-agent`](../adam-llm-agent/README.md).

## Batch, one run per batch (ADR 0098, slice D4)

`.with_batch(BatchOptions::default())` turns on OpenAI Batch: `ModelClient::serves` then lists `Batch` (window 24 h,
`/v1/responses` only, at most 50,000 requests and 200 MB, `Retention::Days(30)`, **no lookup by key**) and `jobs()` is
`Some`. A job port only: `complete` and `stream` of a `Bulk` call stay `Unsupported`. The job id is `batch:<batch id>`. A submit goes
by the request's `urgency` (`Bulk` a batch, `Deferred` background); one for a mechanism that is off is `Unsupported`.

| Call | Request |
|---|---|
| `submit` | `POST /files`, `multipart/form-data`, `purpose=batch`, one line `{"custom_id": <job key>, "method": "POST", "url": "/v1/responses", "body": <the request>}`; then `POST /batches` with `input_file_id`, `endpoint`, `completion_window: "24h"` and `metadata.adam_custom_id` (the key, when it fits 512 characters). Never polls |
| `poll` | `GET /batches/{id}`. `validating`, `in_progress`, `finalizing`: `Pending`. `cancelling`, `cancelled`: `Cancelled`. `failed`: the batch refused, class `Invalid` (a code with `limit` in it: `RateLimited`). `completed`, `expired`: `GET /files/{output_file_id}/content`, then the error file, and the line of this batch (by `custom_id`) is read |
| the line | `status_code` 200: the response body, as a synchronous call's `ModelResponse` (`Done`). Another status: the class that status has for any call (429 `RateLimited`, 5xx `Transient`, 400 `Invalid`, 401 `Unauthenticated`). An `error` object: classed as an error inside a body is (`rate_limit` `RateLimited`, `invalid_request` `Invalid`, else `Transient`). Code `batch_expired`, or an `expired` batch with no line: **`JobPoll::Expired`** |
| `cancel` | `POST /batches/{id}/cancel`; a `409` (the batch already ended) is `Ok`; a `404` is `NotFound` |

**Expiry.** `JobPoll::Expired` is not an error: the run submits again one level more immediate
([`adam-llm-agent`](../adam-llm-agent/README.md)). A line that ran in time is still its answer.

**The person's pair.** Every request above is `HttpEndpoint::request_at`: the credential provider sees each one's method and
URL, bound to the run in `JobScope`, so `InjectedRun` sends `X-Run-Id`, `Prompt-User-Signature` and `Prompt-Binding` with the
upload, the create, each poll, the download and the cancel. adam signs nothing. `tests/batch.rs` checks that each request names the run.

What was *verified* of OpenAI's batch API on 2026-12-03, and what is *unverified*: [the agent page](../../.agents/docs/reference/openai-batch.md).

## Mixed batches (ADR 0098, slice D11)

`.with_mixed_batches(MixOptions::new(window, max_lines))` (**off by default**, with `.with_batch`) puts the `Bulk` calls of
several runs in one upload with a manifest; each run keeps its own job id `batch:<id>#<base64url key>`. A call with no
run, or no pair, takes the one-run path (never dropped). One run's `cancel` abandons its
line; the batch is cancelled only when every line is. The gateway's contract:
[Mixed batches](../../docs/reference/mixed-batches.md); the rules and tests: [agent page](../../.agents/docs/reference/mixed-batches.md).

## Facts about the API

*Verified 2026-12-03* against the [background guide](https://developers.openai.com/api/docs/guides/background):
`background: true`; `background_options.completion_window` is `soonest` (the default), `2h` or `8h`; `2h` and
`8h` omit `stream`, only the default window streams; keep polling `GET /v1/responses/{id}` while the status is
`queued` or `in_progress`; `POST /v1/responses/{id}/cancel`; a stream resumes with the last event's
`sequence_number` as `starting_after`, as `GET /v1/responses/{id}?stream=true&starting_after=42`; "Background
mode temporarily stores response data even when you set `store` to `false` or use Zero Data Retention."; a
response created without streaming cannot be streamed later. *Unverified*: that `starting_after` returns the
events strictly after that number (the guide's wording is "resume"); that the discounted windows need the
Standard service tier (ADR 0098's reading; the client sends no `service_tier`); that `cancel` takes an empty
body (the guide's `curl` sends none); the exact status of a cancelled response and the `code`s of a failed
one; that a gateway passes `background` and these paths through.

Verified 2026-11-29 against OpenAI's reference and guides, with the sources, on the
[evidence page of ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md#slice-w2-the-facts-the-parser-was-written-from).
Not confirmed (*unverified*): that a gateway forwards `store`, `include` and a `function_call_output`
that carries images unchanged; that `include` is accepted for a model that does not reason.

## Journal size

A turn is journaled with the provider's items (opaque, never logged or shown). Bound, from
`tests/wire.rs`: the stored message is at most the raw items, plus the neutral text and arguments it
keeps beside them, plus 512 bytes of binding. The encrypted blob dominates and its size is the
provider's (not documented); measured with a blob of 2, 8 and 32 KiB, a turn costs the blob plus
about 0.8 KiB.

## Tests

`cargo test -p adam-model-responses`: `tests/background.rs` (background mode against a mock), `tests/conformance.rs` and
`tests/jobs_conformance.rs` (shared suites), `tests/batch.rs` (OpenAI Batch: flow, statuses, expiry, cancel, request signature), `tests/batch_conformance.rs` (the job suite against a mock of files and batches,
also with mixing), `tests/mixed.rs` (mixed batches), `tests/wire.rs` (the first request, replayed items, stream failures, images, the journal bound), `tests/chain.rs` (chained turns, recovery) and unit tests of the client. No network.
`tests/wiremock_compose.rs` is the client against the `mock-openai` WireMock of `compose.yaml` (answers streamed or
not, the error scenarios) and every scripted model (`mock-coder`, `mock-assistant`, `mock-researcher`, `mock-painter`)
played as a completion and as a stream, which must say the same. It
passes without doing anything unless `ADAM_TEST_MOCK_OPENAI_URL` is set (the mock's root, no `/v1`; CI sets it). `tests/live.rs` makes
one real tool round trip when `ADAM_TEST_OPENAI_BASE_URL` and `ADAM_TEST_OPENAI_API_KEY` are set,
else passes doing nothing; it has **not been run** and the nightly workflow does not run it.

The `aws-lc` feature (default) selects the TLS provider; a host with its own builds with
`default-features = false` (`tools/tls-provider/check.sh`).
