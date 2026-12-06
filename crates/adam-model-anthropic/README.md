# adam-model-anthropic

An `adam_model::ModelClient` for the **Anthropic Messages API**: `POST {base_url}{path}` (by default
`{base_url}/messages`), with streaming and tools, **stateless**, with the `thinking` blocks of a turn
and their signatures kept and sent back to the model that made them.

## Where it sits

An **adapter** of the model port in [`adam-model`](../adam-model/README.md), and the **Messages
wire** of [ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)
(slice W5). It owns the request body, the reading of a message and of its stream events
(`src/wire.rs`); the HTTP, the credentials asked for each call, the `401` retry, the status mapping,
the SSE framing and its caps, and the CA roots are [`adam-model-http`](../adam-model-http/README.md).
The suite every wire passes, `model_client_conformance!` ([`adam-model-testkit`](../adam-model-testkit/README.md)),
runs over this client in `tests/conformance.rs`. Its siblings are
[`adam-model-openai`](../adam-model-openai/README.md) (chat completions) and
[`adam-model-responses`](../adam-model-responses/README.md).

**Selectable in the binaries.** `MODEL_WIRE=anthropic` builds it in `adam-service`
(`MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL_ANTHROPIC_AUTH`, `MODEL_ANTHROPIC_VERSION`); tool search and `thinking`
are not settings there. A host that embeds adam can use it directly. The agent-side notes are in
[the evidence page of ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md).

## API at a glance

| Item | What |
|---|---|
| `AnthropicConfig` | `base_url` (with its version prefix: `https://api.anthropic.com/v1`, or a gateway's `https://gw.example.com/anthropic/v1`), `path` (`/messages`), `api_key: SecretString`, `auth: AuthStyle`, `version` (`anthropic-version`, `2023-06-01`), `timeout`, `extra_headers`; `AnthropicConfig::new(base_url, api_key)` |
| `AuthStyle` | `ApiKey` (`x-api-key`, the default) or `Bearer` (`Authorization: Bearer`, for a gateway that takes one) |
| `AnthropicClient::new(config)` | the client; `Debug` shows the gateway by scheme and host only, never a key, a path or a header value |
| `.with_credentials(DynCredentials)` | the headers of every call come from this provider instead of the key (ADR 0058); request signing (ADR 0086) is one. `anthropic-version` is a default header, so a provider leaves it alone |
| `.with_prompt_cache(Option<CacheTtl>)` | the `cache_control` breakpoints (`FiveMinutes`, the default, or `OneHour`); `None` writes none |
| `.with_tool_search(Option<ToolSearch>)` | send a tool search tool (`Regex` or `Bm25`) and defer the tools a run was given after its first call; off by default |
| `.with_thinking(Option<Thinking>)` | always send this `thinking` member: `Adaptive(display)`, `Enabled { budget_tokens }` or `Disabled`; absent by default |
| `.with_default_max_tokens(n)` | the `max_tokens` of a request with no output cap (the API requires one): 16384 |
| `.with_extra_body(map)` | members merged into every request; `model`, `max_tokens`, `system`, `messages`, `tools`, `tool_choice` and `stream` are refused (`ReservedBodyKey`) |
| `.with_profiles(ModelProfiles)`, `.with_context_window(alias, n)`, `.with_input_modalities(alias, m)` | what `ModelClient::profile`, `context_window` and `input_modalities` answer (ADR 0063, 0088) |
| `.with_message_batches()` | **opt-in**: serve `Urgency::Bulk` with the Message Batches API as `ModelClient::jobs()` (see *Message Batches* below); off by default, because a batch is kept at Anthropic for 29 days |
| `.with_extra_roots(&ExtraRoots)` | `MODEL_CA_FILE` roots, beside the defaults |
| `PROVIDER`, `DEFAULT_VERSION`, `DEFAULT_MAX_TOKENS` | `"anthropic"`, `"2023-06-01"`, `16384` |
| `AnthropicConfigError` | `= adam_model_http::HttpConfigError` |

```rust
use std::sync::Arc;
use adam_model::DynModel;
use adam_model_anthropic::{AnthropicClient, AnthropicConfig};
use secrecy::SecretString;

let model: DynModel = Arc::new(AnthropicClient::new(AnthropicConfig::new(
    "https://gateway.example.com/anthropic/v1",
    SecretString::from("key"),
))?);
```

## What goes on the wire

| adam | Messages |
|---|---|
| `system` | `system`: one text block with the breakpoint (a string when the cache is off) |
| `Message::User` | a user turn of `text` and `image` blocks (`source`: `base64`, `media_type`, `data`); an image with no bytes is its stand-in line |
| `Message::Assistant` of this binding | the turn's **raw content blocks**, in order (`thinking` with `signature`, `redacted_thinking`, `text`, `tool_use`, the tool search blocks) |
| `Message::Assistant`, any other binding | a `text` block and one `tool_use` (`id`, `name`, `input`) per call; the thinking is not sent |
| `ContentPart::File` | refused before any call with `InvalidRequest` (class `Invalid`): this wire cannot send a file by id, and a file is never dropped (ADR 0112) |
| `Message::Tool` | a `tool_result` (`tool_use_id`, `content`: the text, or `[text, image...]`; `is_error` when it failed). The results of one round and a person's next words are **one** user message, results first |
| `tools` | `{name, description, input_schema}`; with a tool search, its tool is first |
| `tool_choice` | `auto` for `Auto` **and for `Allowed`**, `none`, `any` for `Required`, `{"type":"tool","name"}`. The allowed subset is never sent: a changed `tool_choice` invalidates the messages cache, so the call-time refusal of the loop enforces the tier and the modes (ADR 0097, the owner's answer of 2026-11-29) |
| `Message::WordsAdded` | a text block of the user turn at its place, after the tool results and after the cache breakpoint of `system` (ADR 0097, W3b); `system`, `tools` and the breakpoints do not move for it |
| `Message::ToolsAdded` | nothing in the messages; its tools are the suffix of `tools` (the loop sends them there) and carry `defer_loading: true` when the client has a tool search |
| `max_output_tokens`, `temperature`, `top_p` | `max_tokens` (the default when absent), `temperature`, `top_p`. API version `2026-10-21` rejects the last two |
| `metadata` | only its `user_id`, as `metadata.user_id`: the API takes no other member |
| `reasoning_effort` | `output_config.effort` (`minimal` is `low`); `none` is `thinking: {"type":"disabled"}`; with a profile whose `reasoningWire` is `thinking_budget`, `thinking: {"type":"enabled","budget_tokens":n}` (refused when `n` is not below `max_tokens`). A level replaces the extra body's `thinking`, except under `thinking_budget`: the wire overwrites only `thinking.type` and `thinking.budget_tokens` and keeps the object's other members (a gateway's `clear_thinking`); a `thinking` that is not an object is replaced |
| `prompt_cache_key` | not sent: the API has none |

**Cache order and breakpoints.** The cache prefix is tools, then system, then messages. With the
cache on, one `cache_control` is on the last tool the run started with (never a deferred tool: it
cannot carry one), one on the system block, and one on the last block of the history that is not a
thinking block (three of the four the API allows). A tool the history records as added is not "the
tool the run started with", so the breakpoint stays where it was.

The binding of a turn is **model alias, wire and endpoint**. The endpoint id is `anthropic:` and a
fingerprint of the base URL (the path is not part of it), so one URL on two wires is two bindings.
The blocks of a turn are kept in `ProviderTurn::items` (stamped by the client) and go back only to
the same binding; on any other the request is rendered from the neutral fields, so a switch loses
the thinking and nothing else. A modified thinking block is a `400`, which is why they are never
rebuilt from the neutral fields.

What comes back: the `text` blocks as text; `tool_use` blocks as calls (a streamed input that is not
JSON becomes `ToolCall::invalid_arguments`, as on the other wires); `thinking` text as
`ModelResponse::reasoning` (not in the history). `stop_reason`: `end_turn` and `stop_sequence` are
`Stop`, `tool_use` is `ToolCalls`, `max_tokens` and `model_context_window_exceeded` are `Length`,
`refusal` is `ContentFilter` (the words it said are the text), `pause_turn` is `Other("pause_turn")`
(a server-tool loop that hit its limit: not resumed here). Usage: `input_tokens` of the API counts
only what no cache served or took, so the client's `input_tokens` is that plus `cache_read_input_tokens`
plus `cache_creation_input_tokens`, which are `cached_input_tokens` and `cache_write_input_tokens`. A gateway's `usage.billing_id` (a string, in the message or in the last `message_delta`) is `Usage::billing_id`; absent when the call was not debited.

A stream is read by its events (`message_start`, `content_block_start`, `content_block_delta` with
`text_delta`, `thinking_delta`, `signature_delta` and `input_json_delta`, `content_block_stop`,
`message_delta`, `message_stop`, `ping`, `error`); `message_stop` ends it and what the blocks add up
to is read by the function that reads a complete body, so a stream and a complete answer are the
same. A stream that ends without `message_stop` is a transient error.

## Message Batches

After `with_message_batches()`, `ModelClient::serves` adds `Mechanism::Batch` (urgency `Bulk`): window 24 h,
at most 100,000 requests or 256 MB, the Anthropic wire only, retention `Days(29)`, **no lookup by key**
(the API cannot list batches by `custom_id`, so `find` answers `None` and a submit made twice makes two
batches), and `jobs()` returns the client as a `ModelJobs` ([ADR 0098](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md),
slice D5). A call is **one request in one batch**; nothing waits here, and dropping a future never cancels.

| Job port | Request |
|---|---|
| `submit(key, req)` | `POST {base}/messages/batches` with `{"requests": [{"custom_id", "params"}]}`; `params` is the body a normal call builds (no `stream`); `custom_id` is `adam-` and 48 hex digits of the SHA-256 of the key (the API takes 1 to 64 of `[A-Za-z0-9_-]`, a key holds `/` and `:`); returns the batch's `id` |
| `poll(id)` | `GET .../batches/{id}`: `in_progress` and `canceling` are `Pending`; `ended` reads `GET .../batches/{id}/results` (JSON lines, one request, so one line) |
| the line | `succeeded`: the `message`, parsed by the parser of a normal answer (`thinking` blocks with their `signature`, `redacted_thinking` and the usage as they come); `errored`: classed from `result.error`'s type as an `error` event is; `canceled`: `Cancelled`; `expired`: `JobPoll::Expired` (not an error: the run submits again one level more immediate) |
| `cancel(id)` | `POST .../batches/{id}/cancel`; if the API refuses it (a batch that ended), the batch is read once and `ended` or `canceling` is `Ok` |

An id is checked (letters, digits, `_`, `-`, at most 128) before a request is made, and an id that fails is
`NotFound`, as is a `404`. Every request goes through the shared signed path, so a credential provider sees
the submit, each poll, the results read and the cancel with their methods and URLs. The usage is what the
result reports: cached tokens are recorded when there are some and **never required** (cache hits in a batch
are best-effort), and the 50% discount is not written into it. A batch is slow, so the 1-hour cache
(`with_prompt_cache(Some(CacheTtl::OneHour))`) gives better hits than the default five minutes.

## Errors

Statuses are mapped by `adam-model-http` (`529`, `500`, `504` transient; `429` rate limited with
`Retry-After`; `401` and `403` authentication; the rest of `4xx` invalid). A `400` whose message says
the prompt is too long is `ModelError::ContextLength` (*unverified* wording: see below). An `error`
event, or a `200` whose body is an error, is classed from its `type`: `overloaded_error`, `api_error`,
`timeout_error` transient; `rate_limit_error`; `authentication_error` and `permission_error`
authentication; `invalid_request_error`, `not_found_error`, `request_too_large`, `billing_error`
invalid. No retries are made here.

## Facts the wire rests on

*Verified 2026-11-29* from platform.claude.com (pages in parentheses): the `x-api-key` and
`anthropic-version` headers, `2023-06-01` still accepted and `2026-10-21` the newest, which removes
`temperature` and `top_p` (versioning); the event names, the delta types and the shape of a stream
with thinking and a tool (streaming); `thinking` blocks must go back complete and unmodified with
their signature, `redacted_thinking` with `data`, `thinking.type` `adaptive`/`enabled`/`disabled`
and `display` `summarized`/`omitted` (thinking); `output_config.effort` `low`..`max` (effort); the
cache order, `cache_control` with `ttl: "1h"`, four breakpoints, the usage fields, what a changed
`tool_choice` invalidates (prompt caching, tool use with prompt caching); `defer_loading`, the tool
search tool types, that every tool is still sent and that a deferred tool cannot carry
`cache_control` (tool search); `tool_result` with `is_error`, image content, results first in one
user message (handle tool calls); the stop reasons (handling stop reasons); the error types and
statuses and the `error` event (errors, streaming).

*Verified 2026-12-03* from the batch processing page
(https://platform.claude.com/docs/en/build-with-claude/batch-processing) and the cancel reference
(https://platform.claude.com/docs/en/api/messages/batches/cancel): the endpoints above; `stream`, `speed`,
`fallbacks` and `max_tokens: 0` are not supported in a batch; `custom_id` is 1 to 64 of `[A-Za-z0-9_-]`;
`processing_status` is `in_progress`, `canceling` or `ended`; four result types, `result.error` in the
standard error shape; results in any order, matched by `custom_id`; 100,000 requests or 256 MB; expiry after
24 hours, most batches within 1 hour; request and response data kept for 29 days, results downloadable for
29 days; 50% off, stacking with prompt caching, cache hits best-effort (30 to 98 percent seen).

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
