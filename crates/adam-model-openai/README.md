# adam-model-openai

An OpenAI-compatible `adam_model::ModelClient`: chat completions over HTTP,
with streaming and tool calling.

## Where it sits

An **adapter** of the model port in [`adam-model`](../adam-model/README.md).
It speaks `POST {base_url}/chat/completions`, so it works with any server or
gateway that mirrors that protocol. Agents hold an `adam_model::DynModel` and
never see this crate's types. Retries are not done here: failures map onto
`ModelError` and the runtime decides.

It is the **chat wire** of [ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md):
the request body and the reading of chat chunks live here (`src/wire.rs`), and everything the
wires share (the HTTP client, the credentials asked for each call, the `401` retry, the refusal and
status mapping, the SSE framing and its caps, the CA roots, the endpoint id) lives in
[`adam-model-http`](../adam-model-http/README.md) (slice W0, no behaviour change). The public
names below are unchanged: `ExtraRoots`, `MAX_CA_FILE_BYTES` and `endpoint_for_logs` are
re-exported, and `OpenAiConfigError` is now an alias of `adam_model_http::HttpConfigError` (same
variants, same classes). The suite every wire passes, `model_client_conformance!`, runs over this
client in `tests/conformance.rs` ([`adam-model-testkit`](../adam-model-testkit/README.md)).

## API at a glance

| Item | What |
|---|---|
| `OpenAiConfig` | `base_url`, `api_key: SecretString`, `timeout`, `extra_headers`; `OpenAiConfig::new(base_url, api_key)` |
| `OpenAiCompatible::with_credentials(DynCredentials)` | the headers of every call come from this provider instead of `api_key` ([ADR 0058](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md)); see *Credentials* below |
| `OpenAiCompatible` | the client: `OpenAiCompatible::new(config)`, `.with_max_tokens_field(field)`, `.with_extra_body(map)` (members merged into every request), `.with_echo_reasoning(Some(field))` (send reasoning back), `.with_prompt_cache_key(true)` (send `ModelRequest::prompt_cache_key` as the body's `prompt_cache_key`; off by default; a `with_extra_body` member of the same name wins; whether every gateway accepts it is *unverified*; OpenAI's reference page could not be fetched on 2026-11-15, so the field name is *unverified* against a primary source too), `.with_service_tier(ServiceTier::Flex | Spot)` and `.with_tier_budget(TierBudget)` (a cheaper service tier for `Deferred` calls, **off by default**; see *Service tiers* below), `.with_context_window(alias, tokens)` (what `ModelClient::context_window` answers for that alias when its profile names no `contextWindow`; nothing is sent) |
| `OpenAiCompatible::with_profiles(ModelProfiles)` | the deployment's per-model profiles (`MODEL_ALIASES_FILE`): `ModelClient::profile` answers them, a request's `reasoning_effort` goes out through the model's `reasoningWire`, after the extra body (*Reasoning effort*), and a profile's `contextWindow` is what `ModelClient::context_window` answers for its alias, over `with_context_window` (`adam_model::resolve_context_window`, ADR 0088) |
| `PROVIDER` | `"openai"`: what `ModelClient::provider` says for this client, whatever gateway is behind it |
| `ReasoningField` | `ReasoningContent` (`reasoning_content`) or `Reasoning` (`reasoning`): the member that carries reasoning when a client echoes it |
| `MaxTokensField` | `MaxTokens` (default) or `MaxCompletionTokens`, for models that want the newer field name |
| `ExtraRoots`, `OpenAiCompatible::with_extra_roots(&roots)` | `MODEL_CA_FILE` ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md) decision 9): `ExtraRoots::read(path)` or `from_pem(bytes)` reads a PEM bundle and checks it with the TLS backend (a file that cannot be read, is not PEM, holds no certificate or one the backend refuses is `InvalidCaFile`); `with_extra_roots` builds the client again trusting them **beside** the default roots, for the model endpoint only. `Debug` says how many |
| `OpenAiConfigError` | `= adam_model_http::HttpConfigError`: invalid configuration: `InvalidBaseUrl`, `InvalidHeader`, `InvalidApiKey`, `ReservedBodyKey`, `InvalidCaFile { reason, source }`, `CaFileTooLarge { limit }` (a file over `MAX_CA_FILE_BYTES`, 1 MiB, not read past it), `CredentialHeader` (an `extra_headers` entry named `authorization` or `proxy-authorization`), `Client`; the last four are new and the enum is `#[non_exhaustive]`; see *Errors* |

```rust
use std::sync::Arc;
use adam_model::DynModel;
use adam_model_openai::{OpenAiCompatible, OpenAiConfig};
use secrecy::SecretString;

let model: DynModel = Arc::new(OpenAiCompatible::new(OpenAiConfig::new(
    "https://gateway.example.com/v1",
    SecretString::from("sk-..."),
))?);
```

Behaviour (details in the crate docs, `src/lib.rs`):

* A tool call the server gave **no id** (or an empty one) gets one made up: `call_` and 16 random hexadecimal digits, new for every
  call of every response and the same in the stream and in the assembled message. It used to be `call_0`, `call_1`... in every
  turn, and an id is what ties a person's answer to the call that asked. The agent journals the response with its ids, so a
  resumed run reads the ones that were made (`adam-llm-agent`'s `call_ids_a_client_made_up_are_journaled_and_a_resumed_run_keeps_them`).
* `Retry-After` (seconds or HTTP date) surfaces in `ModelError::RateLimited`.
* `timeout` bounds a whole `complete` call; for `stream` it bounds the wait
  for headers and then the silence between chunks.
* Response size caps, all constants: a body over 16 MiB, an SSE line over 1 MiB,
  one event's `data:` over 4 MiB, or a stream over 64 MiB is refused with a
  `Protocol` error (class `Corrupt`) before the buffer grows past the cap. A
  gateway that streams one endless line can no longer grow the process without bound.
* The key is a `SecretString`, sent as a sensitive `Authorization: Bearer`
  header, and never appears in `Debug`, errors or logs. An empty key sends no
  header. It is the default credentials provider (`StaticBearer`), asked for each call like any other. The gateway's address is not shown either: the `Debug` of `OpenAiConfig` and of
  `OpenAiCompatible` print its scheme, host and port only (`endpoint_for_logs(url)`, public: `<unset>` for a blank
  one, `<set>` for one that is no absolute URL), because a deployment keeps the address in a secret
  (an internal host, a tenant in the path, a key in the query).
* A message whose content has several text parts (a continued conversation merges adjacent
  user messages) goes out as **one string**, the parts joined with a blank line (`\n\n`); the
  parts stay in the stored state. An array of typed parts is for a part that is not text
  (`ContentPart::Image`; a `ContentPart::File` is refused, see below), so a chat template that wants a string content always gets one.
* A request with a file named by id (`ContentPart::File`) is refused before any call, with `InvalidRequest` (class `Invalid`): this wire cannot send a file by id, and a file is never dropped (ADR 0112).
* Tool-call arguments that are not JSON do not fail the call: the response carries the call with `ToolCall::invalid_arguments` set to the raw text (cut at 8 KiB, with a marker saying how much) and `arguments` the JSON string `INVALID_ARGUMENTS_MARKER`, and the agent answers it with an error. A call like that is sent back to the provider with `{}` as its arguments. A call with no name is still `Protocol`.
* A tool call whose arguments are complete is announced while the stream goes on: `ModelDelta::ToolCallComplete` with
  the call the assembled response holds (the same id, name and arguments), once per call, the first time the accumulated
  argument text parses as a JSON object, and for a call whose text never does (empty, or not JSON) immediately before
  `Finished` ([ADR 0049](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0049-the-tool-calls-of-a-turn-run-at-the-same-time.md), amended). A
  provider that sends the id and the name in one chunk and the arguments in later ones is announced when the arguments
  close, never as `{}`; a provider that sends a whole call in one chunk is announced in that chunk, after its
  `ToolCallStarted`; and a provider that sends the arguments before the name is announced when the name arrives (a call
  with no name is not a call: `finish` refuses it), never skipped.
* A transport failure is a `Transient` that keeps the `reqwest` error as its `source`, except a connection that could
  not be made (refused, no route, a name that does not resolve), which is `Unreachable`, of class `Transient` too. A
  timeout, the connect timeout included, stays `Transient`, and so does a TLS handshake that failed (a `rustls::Error`
  anywhere in the chain, `io::Error`s opened with `get_ref`): `transient model error: TLS handshake failed`, since
  waiting cures neither a CA not trusted nor a name that does not match.
  **Visible change:** a refused connection's message was `transient model error: connection failed` and is now
  `the model endpoint could not be reached`; a body that is not JSON is a `Protocol`
  that keeps the parser's error. The message does not repeat the source.
* A response that stops short is `Transient`, so the runtime retries the turn: a stream (or `[DONE]`)
  that ended with no `finish_reason`, a last chunk cut off mid-JSON, a body cut off mid-JSON. A *complete*
  chunk that is not JSON, and a complete non-streamed body whose choice has no `finish_reason` (absent or
  `null`), stay `Protocol`: a server that never sends it fails fast, not after every retry.

## Opaque members (Gemini `thought_signature`)

A provider's members this client does not model (`extra_content` on a message or on a tool call, such as
Gemini 3's `extra_content.google.thought_signature`) are kept value for value, streamed or not, stored
with the turn, and sent back only to the model alias and endpoint that made them (a run that switched
model sends none). In a stream, a call's members merge across its deltas by index: objects merge
member-wise, a scalar's last value wins, strings are never concatenated. adam's own `extra_content.adam`
is stripped. Tests: `tests/http.rs` (`a_tool_calls_extra_content_survives_the_next_request`,
`streamed_tool_call_extra_content_survives_the_next_request`,
`a_streamed_extra_content_split_across_deltas_is_merged_and_survives_a_journal_round_trip`,
`opaque_members_are_dropped_when_the_run_changes_model`). Google's docs do not show a streamed chunk:
the streamed shape is *unverified* (2026-12-03).

## See also

[`adam-model`](../adam-model/README.md),
[`adam-llm-agent`](../adam-llm-agent/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md):

- [TLS provider](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#tls-provider)
- [Images](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#images)
- [A provider's opaque members](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#a-providers-opaque-members)
- [Reasoning](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#reasoning)
- [Reasoning effort](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#reasoning-effort)
- [Usage](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#usage)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#errors)
- [Credentials](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#credentials)
- [Features and environment](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#features-and-environment)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model-openai/README.md#tests)

## The gateway's billing id

`usage.billing_id` (a string, in a completion or in the last chunk of a stream, `stream_options.include_usage`) is `Usage::billing_id`,
at most 128 bytes (`MAX_BILLING_ID_BYTES`; an empty or longer one is not kept). The Responses and Messages wires read it the same way (in
`response.usage` of the final event, in the last `message_delta`), and a sum of calls (`saturating_add`, the task's totals) has none. It is absent when the call was not debited, and a value that is not a string is ignored, not an error. Test: `src/wire.rs`
`the_gateways_billing_id_is_kept_when_present_and_absent_otherwise`.

## Batch (ADR 0098, slice D12)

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

## Service tiers (ADR 0098, slice D7)

`with_service_tier` makes a `Deferred` call on a cheaper tier: the body carries `service_tier`, and `serves` lists
`Mechanism::Tier` (chat wire, nothing kept at the provider; DeepInfra's flex declares its 10 minute window). An
`Interactive` or `Bulk` call never sends a tier. A `service_tier` member of `with_extra_body` wins over it (it is not a
reserved key, so a deployment that already sets it by hand keeps working).

| Tier | Word | Provider | What the provider says | Source |
|---|---|---|---|---|
| `ServiceTier::Flex` | `service_tier: "flex"` | DeepInfra | 20% below standard; waits up to 10 minutes for capacity, then runs or answers `429`, **not billed**; a model without flex is served at the standard tier and price | *verified 2026-12-03*, <https://deepinfra.com/blog/flex-service-tier> |
| `ServiceTier::Spot` | `service_tier: "spot"` | Fireworks | 50% of standard; "under high load, requests can return `429` or `503`, so retry or fall back to Standard". Whether the member goes in the body is not stated: *unverified* | *verified 2026-12-03* (the word), <https://docs.fireworks.ai/guides/large-workloads> |
| OpenAI flex | n/a | OpenAI | being wound down; no tier is built for it | *verified 2026-11-29*, <https://developers.openai.com/api/docs/guides/flex-processing> |

Fireworks' flex is a model id and not a parameter, so it is not a `ServiceTier`.

**No capacity** (`ModelError::NoCapacity`, class `Transient`) is told from an ordinary rate limit by the status and
the words of the body, and only on a tier call: a `503`, or a `429` whose body contains `capacity` (any case).
Neither provider documents the body of those answers (*unverified* 2026-12-03), so the `429` rule reads words, not a
field; a `429` with any other body stays `RateLimited`. An answer that carries a problem type of the gateway's own is
the gateway's refusal and is never read as no capacity.

**The retry loop is inside the client** (`complete` and the start of `stream`), not in the run: it needs the body of
the answer, it must not spend a run's retry or its park (ADR 0067) on a provider blip, and nothing of it is journaled
because nothing was billed. `TierBudget { retries: 2, backoff: 2 s (doubling), max_wait: 30 s, fall_back: true }` is
the default: the first attempt, two retries, never more than 30 s of waiting in all, a `Retry-After` honoured up to
that cap. When it is spent the call is made again **without the tier**: a `warn` line of target `adam_model::urgency`
(`asked=deferred served=interactive mechanism=stream cause="no_capacity"`) and the same note on the response's usage
(`UrgencyNote`, `Downgrade::NoCapacity`). With `fall_back: false` (for a deployment that refuses a dearer call than it
asked for) the call ends with `NoCapacity` instead.

**Billing.** An answer of no capacity is an error: it has no response, so no tokens and no cost reach the usage a
call reports; only the attempt that ran does (`tests/tier.rs`, whose `429` body holds a usage that must never appear).

Tests: `tests/tier.rs` (wiremock). No deployment setting turns the tier on yet: a host calls `with_service_tier`.
