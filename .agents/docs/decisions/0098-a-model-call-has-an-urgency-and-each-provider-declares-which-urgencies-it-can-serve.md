# 0098: the evidence, the facts and the gates

For people: [0098. A model call has an urgency](../../../docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md),
which states the decisions. This page holds what today's code offers (with `path:line`), the provider facts with their
pages, what complicates the plan, and what each slice must prove. Surveyed at `origin/main` `67e5fbad` on 2026-11-29;
line numbers are at that commit, re-read them before a slice. Nothing is built.

## What exists, and what the plan reuses

| Piece | Where | Used as |
|---|---|---|
| `ModelClient`: `complete`, `stream`, then provided methods `provider`, `context_window`, `input_modalities`, `profile` | `crates/adam-model/src/client.rs:13-65` | `serves` and `jobs` are two more provided methods: no implementer breaks (rule 2) |
| `ModelRequest`, serde-defaulted fields; `extra_body`, per-call `headers`; `RESERVED_BODY_KEYS` | `crates/adam-model/src/types.rs:11-42`, `:77` | `urgency` is one more defaulted field; the body keys a mechanism owns (`background`, `service_tier`, `stream`) join the reserved set so a caller cannot set them by hand |
| `ModelResponse`, `Usage` (`cached_input_tokens`, `cache_write_input_tokens`) | `types.rs:616`, `:690` | a finished job returns the same two types; `Usage` gains no required member |
| `ModelError` and its `Classify` | `crates/adam-model/src/error.rs:16`, `:151-167` | a failed line reuses these classes; `ErrorClass::Unsupported` exists (`crates/adam-error/src/lib.rs`, variant list ending `Unsupported`, `Corrupt`, `Internal`) for the `fail` fallback |
| A run parked on the model: `ModelPark::{Timer, UntilWoken}`, `ModelWait` (`wake_at`, `parks`, `parked_since`), `MAX_MODEL_BACKOFF` 15 min, `DEFAULT_MODEL_PARK_LIMIT` 24 h, the same call made again in a new journaled step | `crates/adam-llm-agent/src/model_wait.rs:23-27`, `:72-106`; doc at `agent.rs:2210-2240`; `MODEL_PARK_LIMIT` at `crates/adam-service/src/config.rs:42` | the carrier of the wait. `ModelWait` gains an optional `job` (provider, mechanism, id, key); it is read leniently, so an older journal still loads. The 24 h default limit equals the batch window: a `Bulk` park needs its own limit (window plus margin), not `MODEL_PARK_LIMIT` |
| A remote task: `ToolError::AwaitRemote`, `PendingWait::Remote`, a journaled `poll:<call id>` step, `Tool::poll_remote`, `RemotePoll` | `agent.rs:2202-2213`, `:5446`, `:6831`, `:8424`; `crates/adam-llm-agent/src/tool.rs:246`, `:406` | the pattern for submit-then-poll: a replay sees the recorded answers and does not ask twice |
| The model call sites | `agent.rs:3711` (streamless `complete` in a `select!` with the cancel token), `:4554` (the summary call) | where `resolve` runs; each park and resume path is reused |
| Request signing: `X-Run-Id`, certificate chain, SHA-256 of the exact body, a call without a run is `InvalidRequest` | `crates/adam-model/src/signed.rs:125-135`; ADR 0086 | every submit, upload and poll goes through `SignedRequests`; a call that cannot be signed is not sent |
| Attempt identity: `AttemptId::for_call(run, call_id)` | `crates/adam-memory/src/types.rs:30` | the provider's `custom_id` / key |
| The reviewer port, returns `ReviewError` whose class says retry or not | `crates/adam-memory/src/reviewer.rs:172-179` | its calls are `Bulk`; an expired job is a retry at one level up |
| `SiMemory` (`record`, `observe`, `recall`, `sweep`) | `crates/adam-memory/src/lib.rs:270-313` | the refinement that runs `Bulk` |
| Scheduled firing: `is_unattended`; a schedule is a parked run | ADR 0060; `agent.rs` doc at `:2224-2230` | `Deferred` by default; the off-peak wait uses the run's due time |

## The facts and their sources (*verified 2026-11-29*, read from the live pages)

* **OpenAI Batch** ([guide](https://developers.openai.com/api/docs/guides/batch)): 24 h is the only completion window;
  "50% cost discount compared to synchronous APIs"; supports `/v1/responses` and `/v1/chat/completions`; up to 50,000
  requests or 200 MB per batch; output files are kept 30 days.
* **OpenAI background mode** ([guide](https://developers.openai.com/api/docs/guides/background)):
  `background_options.completion_window` is `soonest` (no discount, the default), `2h` (30% below Standard) or `8h`
  (40% below). The discounted windows need the Standard service tier. Only `soonest` can stream; for `2h` and `8h`
  omit `stream`. A dropped stream resumes with `starting_after`. Poll `GET /v1/responses/{id}` while the status is
  `queued` or `in_progress`, or use the `response.completed` webhook; cancel with `POST /v1/responses/{id}/cancel`.
  "Background mode temporarily stores response data even when you set `store` to `false` or use Zero Data Retention."
* **OpenAI flex** ([guide](https://developers.openai.com/api/docs/guides/flex-processing)): "Flex is unavailable on
  GPT-6.2 Astra and GPT-6.2 Sol, and we won't be adding it to future models." No adapter is built for it.
* **Anthropic Message Batches** ([page](https://platform.claude.com/docs/en/build-with-claude/batch-processing)):
  "most batches completing within 1 hour"; a batch expires after 24 h; 50% of standard prices, and the discount stacks
  with prompt caching (cache hits are best-effort); `stream` is not supported; 100,000 requests or 256 MB per batch.
* **DeepInfra** ([introduction](https://docs.deepinfra.com/batch/introduction), [endpoints](https://docs.deepinfra.com/batch/batch-endpoints)):
  an OpenAI-compatible files-and-batches flow (JSONL) at `https://api.deepinfra.com/v1/openai`; 20% below real time;
  24 h only; `/v1/chat/completions`, `/v1/completions`, `/v1/embeddings`, and `/v1/responses` "not yet"; 50,000 lines or
  200 MB per file; 100 concurrent batches. Flex ([post, 2026-07-14](https://deepinfra.com/blog/flex-service-tier)): a
  synchronous request with `service_tier: "flex"`, 20% off, best effort, waits up to 10 minutes for capacity, then runs
  or returns a 429 that is not billed.
* **Fireworks** ([batch](https://docs.fireworks.ai/guides/batch-inference), [large workloads](https://docs.fireworks.ai/guides/large-workloads)):
  the batch API is paused (new jobs return 501, stored batch data will be deleted); spot is 50% of Standard,
  best-effort, may return 429 or 503; flex is 50%, slower but not preempted, on a few models; preemptible deployments
  are 50% off on-demand.
* **DeepSeek** ([pricing](https://api-docs.deepseek.com/quick_start/pricing)): no batch API on the page; "Off-peak rates
  are half of the peak rates"; peak is 01:00-04:00 and 06:00-10:00 UTC, Monday to Friday, excluding Chinese public
  holidays; its API offers a Responses endpoint.
* **Together** ([batch](https://docs.together.ai/docs/batch-inference)): its own batch API, 24 h best-effort; the
  discount covers listed models and the only one listed is `whisper-large-v3`; 50,000 requests or 100 MB per batch;
  files kept 7 days.
* **OpenRouter** ([batch quickstart](https://openrouter.ai/docs/projects/docs/batch-quickstart)): its own batch API,
  requests inline, 24 h only; `/v1/chat/completions`, `/v1/responses`, `/v1/messages`; no discount of its own, "You pay
  the price of the provider that runs the batch", it picks the cheapest batch provider; no streaming.
* ***Unverified*** (third-party trackers only): Mistral and Gemini batch at 50% off; Groq's 50% was a promotion that
  ended in April. **Unverified** also: whether the production gateway passes any of the above through; whether any
  provider offers a lookup of a job by a client key (OpenAI batch `metadata` is believed to; Anthropic is not known to).

## What complicates the plan

1. **The one-call step.** `agent.rs:3711` and `:4554` make a call inside one journaled step and a park today means
   "refused, call again". A job park means "accepted, ask later": the step must journal twice (intent, then job id) and
   a replay must tell the three states apart (no intent, intent without id, id). A test per state is the gate of D3.
2. **The crash window.** Between the provider accepting a job and the journal there is a window no run can close. The
   plan makes it a known, counted duplicate for providers that cannot be looked up, and asks for a lookup key where
   they can. It is not claimed away.
3. **Signing binds one run.** `signed.rs:125-135` refuses a call with no run and the signature hashes the exact body,
   so today a batch file can only hold one run. The owner chose mixed batches (2026-11-29), so D11 adds a manifest:
   the batch-level signature covers `(custom_id, run id, body hash)` per line, the verifier checks every line against
   it and refuses the whole upload on one mismatch, and each run journals its own attempt id and job id. Until D11
   lands, D4 and later batch one run per file.
4. **The park limit equals the window.** `DEFAULT_MODEL_PARK_LIMIT` is 24 h (`model_wait.rs:23`) and a batch is 24 h:
   a `Bulk` park must have its own limit from `Serves` (window plus a margin), or every expired batch looks like a
   failed run at the same moment.
5. **Streaming is the interface of the card.** The `text-stream/v1` and `steps/v1` extensions assume a stream; a
   `Bulk` or `Deferred` turn emits a `waiting on provider` state and no deltas. What the clients show for it is
   another-agentic-system's call (open question below).
6. **`usage/v1` is shared.** `urgency` and `discount` are optional members of a contract the platform owns
   (`docs/reference/extensions.md:29`); they are added only as optional.
7. **Wires first.** D2 needs the Responses wire (W2 of ADR 0097), D5 the Anthropic wire (W5), and D3 needs the shared
   HTTP of `adam-model-http` (W0): none exist yet. Until they do, a Chat-Completions batch (D4 on `chat`) is the one
   deferred path that can ship on today's `adam-model-openai`.
8. **A mock per mechanism.** The compose stack has WireMock mocks of `/v1/responses` and `/v1/messages` only after W6
   of ADR 0097; batch and files mappings are new (`docs/reference/dev-stack.md`).
9. **Retention is not uniform.** OpenAI Batch keeps output 30 days and Together 7 days; background mode stores even with
   `store: false`. `Serves` declares it, and `MODEL_URGENCY_RETENTION=forbid` must make `resolve` skip those mechanisms
   for a run under a no-retention agreement; a test pairs each mechanism with it.

## What each slice must prove, and how to check

| Slice | Check (beyond the table of the page for people) |
|---|---|
| D1 | `cargo test -p adam-model`: a table over `Urgency` x `Serves`; a `trybuild` case where a `match` without an arm fails (rule 3); a property: `resolve` never returns a level lazier than asked; with `fail` and no support, class `Unsupported`; the usage note names `asked` and `served`; an unset or unknown setting is exit 78 |
| D2 | wiremock sequence `queued`, `in_progress`, `completed`; `2h` and `8h` bodies carry `background: true` and the window and no `stream`; a stream cut at event N resumes with `starting_after=N`; the retention flag is declared |
| D3 | a `model_jobs_conformance!` run on a fake `ModelJobs`; a store-backed test kills the step after submit and before the journal of the id (one possible duplicate, counted), and after the id (zero); a replay polls; cancel reaches the provider |
| D4 | mapping of a failed line (429, 5xx, a refusal) to the classes of `error.rs:151-167`; an `expired` batch resubmits one level up and is recorded; the signature covers the upload and each poll |
| D5 | after W5: a thinking block with its signature survives; `Usage.cached_input_tokens` is whatever came; no test requires a hit |
| D6 | DeepInfra refuses `/v1/responses` at `resolve`; Together's listed model is data; OpenRouter's discount is "provider's price", not a number in code |
| D7 | a flex 429 with no capacity is `Transient` and retries within a budget, then falls back with the log line |
| D8 | the off-peak window is a setting; with none set, no run waits; a wake is the run's due time and survives a restart |
| D9 | `bench/` reports cost and latency per mechanism from the owner's configuration (`bench/README.md`); nothing priced is committed |
| D10 | each default of decision 10 has a test; a folder override works; an interactive turn is never deferred; `docs-check` stays green |
| D11 | the verifier (`bin/run-signer`, ADR 0086) checks a manifest of `(custom_id, run, body hash)`; mutations: drop the hash check, drop the run check, accept a partial manifest; each makes a case fail |

Gates for every slice: `cargo fmt --all --check`, the two `clippy` lines, `cargo nextest run` with the CI features,
`cargo test --workspace --doc --locked`, `node tools/docs-check/check-docs.mjs` (*docs OK*), a README update for each
crate that changes (rule 1), and an *Amended* note here when a slice changes a decision.

## Questions that need the owner

1. Does the production gateway pass through the files and batches endpoints, `background`, `service_tier` and provider
   routing? Which upstream sits behind it? (*unverified*)
2. May a batch carry several runs' lines if the verifier accepts a signature of the batch's own (ADR 0086)?
3. May `usage/v1` gain optional `urgency`, `mechanism` and `discount` members, and what should a front show for a run
   waiting on a provider job?
4. Is "the nearest more immediate level, never lazier, never silent" the fallback intended by the owner's cheaper-or-equal
   wording? (The ADR reads it that way.)

## Slice D1, built 2026-11-30

| Piece | Where |
|---|---|
| `Urgency` (ordered `Interactive < Deferred < Bulk`, closed), `Mechanism`, `Retention`, `MechanismSupport`, `Serves`, `Fallback`, `RetentionPolicy`, `UrgencyPolicy`, `Downgrade`, `UrgencyNote`, `Resolution`, `resolve` | `crates/adam-model/src/urgency.rs` |
| `ModelClient::serves` (provided; `Arc`, `ProfiledModel` and the gate forward it) | `crates/adam-model/src/client.rs`, `crates/adam-engine/src/profiled.rs`, `crates/adam-llm-agent/src/gate.rs` |
| `ModelError::Unsupported`, class `Unsupported` | `crates/adam-model/src/error.rs` |
| `Usage::urgency: Option<UrgencyNote>` (left out of the JSON when `None`; a sum keeps it only when both are equal) | `crates/adam-model/src/types.rs` |
| the three settings: `ModelConfig::urgency`, `parse_urgency_policy`; keys `model.urgency.{ceiling,fallback,retention}` | `crates/adam-service/src/config.rs`, `crates/adam-service/src/keys.rs` |

Proofs: the table test `every_urgency_against_every_serves_under_the_default_policy` (and under `fail` and each
ceiling), the property `never_lazier_than_asked`, `fail_refuses_what_is_not_served_with_class_unsupported_and_serves_what_is`,
the log and note test, `the_urgency_settings_default_take_their_words_and_refuse_the_rest` (exit 78 through the shared
`problems`), and the compile tests `crates/adam/tests/ui/pass/urgency_exhaustive.rs` and
`crates/adam/tests/ui/rustc/urgency_missing_arm.rs` (rustc-worded, so `ADAM_TRYBUILD=1`, toolchain 1.98).

Choices the ADR left open: within a level `resolve` takes the first mechanism the client lists; the ceiling is applied
before support, so a lowered call is not a failure under `fail`; a mechanism skipped only by `forbid` reports
`Downgrade::Retention`; `Serves::wires` is declared but `resolve` does not read it until D6 (the signature is the ADR's three arguments).
