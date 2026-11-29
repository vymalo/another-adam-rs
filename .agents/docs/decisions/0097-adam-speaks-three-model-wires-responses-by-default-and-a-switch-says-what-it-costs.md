# 0097: the evidence, the facts and the gates

For people: [0097. Adam speaks three model wires](../../../docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md),
which states the decisions. This page holds how old today's wire is (with `path:line`), the third-party facts with
their sources and dates, what complicates the plan, and what each slice must prove. Surveyed at `origin/main`
`0558d5b1` on 2026-11-29; line numbers are at that commit, re-read them before a slice.

## How old the current wire is

`adam-model-openai` speaks Chat Completions only: `POST {base_url}/chat/completions`
(`crates/adam-model-openai/src/lib.rs:4`, URL built at `:401`), one shape for OpenAI and every compatible gateway.
Everything newer is a gateway extension on top of it:

| What | Where | What it shows |
|---|---|---|
| reasoning is text, read from `reasoning_content` or `reasoning` and echoed back only under `MODEL_ECHO_REASONING` | `wire.rs:81`, `:100`, `:618-672`; `lib.rs:208-218`, `:523` (`echoed`) | no typed reasoning item, no encrypted content: a stateless client cannot give the model its reasoning back unless the gateway invents a field |
| `thinking: {type, budget_tokens}` | `wire.rs:263`, `:364`; `crates/adam-model/src/profiles.rs:147-155` (`ReasoningWire`, three request shapes, only `reasoning_effort` "verified on the deployment's gateway") | three guesses at where a gateway wants the effort; Responses has one place, `reasoning.effort` |
| Gemini `extra_content.google.thought_signature` kept as opaque members | `wire.rs:567`, `:742-754`; `crates/adam-model/src/types.rs:174-211` (`ProviderTurn`), `:585` (`ToolCall::opaque`) | the opaque-member mechanism exists because Chat Completions has no typed place for a turn's provider state; it is the seam decision 2 reuses |
| `prompt_cache_key` behind a flag, `MODEL_PROMPT_CACHE_KEY` off by default | `wire.rs:33`, `:209-212`; `crates/adam-service/src/config.rs:57` | a cache-routing key is optional and off |
| a tool list that can only be edited | `wire.rs:123`, `:185`; `crates/adam-llm-agent/src/agent.rs:187`, `:3881-3895` (the access tier withholds tools from the request, `note_tier_withheld`) | no `allowed_tools`, no `additional_tools`: a tier change edits the array and ends the cache |
| `tool_choice` is `auto`, `none`, `required` or one tool | `crates/adam-model/src/types.rs:151-163` | no allowed-set; a closed enum (rule 3), so a variant is a deliberate break |
| `max_tokens` or `max_completion_tokens` by a switch | `wire.rs:192`; `lib.rs:196`, `:565` | a per-gateway guess; Responses is `max_output_tokens` |
| cached tokens read from `prompt_tokens_details.cached_tokens` | `wire.rs:767-794` | present and enough for decision 5's estimate |
| images as `image_url` data URLs, no `detail` | `wire.rs:421-430` | works; Responses `input_image` is the same idea |
| ADR 0044 recorded that the prefix rule is "*unverified*" on `POST /chat/completions` | `docs/decisions/0044-...md:104` (2026-11-14) | the cache behaviour of the wire adam uses was never confirmed; only the Responses page documents it |

Against that, the facts (*verified 2026-11-29*, OpenAI documentation):

* [migrate-to-responses](https://developers.openai.com/api/docs/guides/migrate-to-responses): better results with reasoning
  models (+3% on an internal SWE-bench), "40% to 80%" better cache utilisation than Chat Completions in internal tests,
  typed Items (`message`, `reasoning`, `function_call`, `function_call_output`), `store`, encrypted reasoning
  (`reasoning.encrypted_content`, stateless with `store: false`, zero data retention), `previous_response_id`, the Conversations API,
  and: *"Starting with GPT-5.4, Chat Completions does not support tool calling with `reasoning_effort` values other than `none`."*
  That last sentence makes the `reasoning_effort` wire of `ReasoningWire` (`profiles.rs:148`) unusable with tools on those models over Chat Completions.
  "Internal tests" are OpenAI's; W7 measures adam's own.
* [responses create](https://developers.openai.com/api/reference/resources/responses/methods/create): `instructions` are not carried over with `previous_response_id`.
* [conversation-state](https://developers.openai.com/api/docs/guides/conversation-state): a `developer` message in the input stays in the chained history.
* [prompt-caching](https://developers.openai.com/api/docs/guides/prompt-caching), "Manage tools with append-only updates": keep tools
  consistent; `tool_choice: "none"` instead of removing tools; `allowed_tools` restricts what is callable while `tools` stays stable;
  tool search with `defer_loading: true`; the `additional_tools` developer input item adds tools mid-thread; `prompt_cache_key`;
  `prompt_cache_retention`; diagnostics `prompt_cache_options.comparison_response_id` returning `prompt_cache_diagnostics` with reasons such as `tools_changed`.
* [tools-tool-search](https://developers.openai.com/api/docs/guides/tools-tool-search): the `additional_tools` item (`type`, `role: developer`, `tools`); the tools are available only after the item.
* [compaction](https://developers.openai.com/api/docs/guides/compaction): `additional_tools` declarations survive automatic compaction; an explicit `compaction_trigger` item does not carry them.
* [reasoning](https://developers.openai.com/api/docs/guides/reasoning): persisted reasoning is reusable only within the same model family.
* Assistants API sunset 2026-08-26 ([assistants](https://developers.openai.com/api/docs/assistants)). A deprecation of Chat Completions: **not announced in what was read (*unverified*)**.
* Tools must be sent again on every Responses request: only a forum thread says so
  ([community.openai.com/t/1368446](https://community.openai.com/t/tools-not-working-after-first-turn-when-using-previous-response-id/1368446)), so *unverified* as official. Decision 2's stateless mode sends them anyway.
* Anthropic ([prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching),
  [tool use with caching](https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-use-with-prompt-caching),
  [tool search](https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool)): the cache prefix order is `tools`, `system`, `messages`;
  changing a tool definition invalidates the whole cache; changing `tool_choice` invalidates only the messages cache; `defer_loading: true` with tool
  search appends a `tool_reference` inline and keeps the cache; every tool, deferred ones included, is still sent on every request; breakpoints are explicit `cache_control`.
* *Unverified, from memory, to be checked in W2 against the docs before the SSE parser is written*: the exact Responses stream event names
  (`response.output_item.added`, `response.output_text.delta`, `response.function_call_arguments.delta`, `response.reasoning_summary_text.delta`,
  `response.completed`, `response.failed`, `error`) and whether a `function_call_output` may carry images.
* *Unverified*: that the production gateway forwards `store: false`, `include`, `allowed_tools` and `additional_tools` to the upstream unchanged.

## What complicates the plan

1. **The tier edits the array today.** `agent.rs:3881-3895` takes tools out of the request when the access tier hides them and records the
   difference in `state.note_tier_withheld`; `tools_appended` is judged on the final request (`:3607`). W3 must change this to: the array is the
   first call's, the tier becomes `allowed_tools` (Responses) or a refusal at call time (elsewhere), and the withheld-set bookkeeping
   (`removed_tools`, `agent.rs:543`, `:597`) moves with it. The tier-hide tests of `crates/adam-llm-agent/tests/prefix.rs` change meaning.
2. **`Message` is Chat-shaped but not Chat-bound.** `Message::Assistant` has `content`, `tool_calls`, `reasoning: Option<String>`, `provider`, `extra_content`
   (`types.rs:217`); that is enough for the neutral render. The typed items go in `ProviderTurn`, whose binding is model and endpoint
   (`is_bound_to`, `types.rs:200`) and **does not know the wire**: two wires on one base URL would share an `endpoint` id. The id is `openai:` plus a hash of the
   base URL (`lib.rs:144`); each new wire must prefix its own and W1 must test that Responses items never reach Chat.
3. **`ToolSpec` is `{name, description, parameters}`** (`types.rs:550`): no `strict`, no `defer_loading`. `ModelRequest` has no allowed set and no tool deltas;
   `ToolChoice` is closed. `Message::ToolsAdded` is a new variant of a closed, tagged enum: a journal written with it is unreadable by an older binary.
4. **Signing.** `SignedRequests` signs the request target of the URL it is given and the SHA-256 of the exact body (`crates/adam-model/src/signed.rs:131-162`, `:188`),
   so a new path or body signs correctly with no change; the body must be the bytes sent (no re-serialisation after signing). `bin/run-signer` has one fallback
   route for every path (`proxy.rs:79`), signs the target as received (`:225`) and forwards it unchanged (`:243`, `:310`); its tests name only `/v1/chat/completions`
   (`:475`, `:673`), so W2 adds one per new path. `StaticBearer` and `CredentialHeaders::bearer` (`credentials.rs:203`, `:294`) send `Authorization: Bearer`; Anthropic wants
   `x-api-key`, which `CredentialHeaders` can carry as any name but no provider builds it: W5 adds one.
5. **Journal size.** Encrypted reasoning items are opaque blobs per turn, journaled value for value; the store bounds and the history budget (ADR 0088) count them. W1 measures a typical turn and states the bound.
6. **Config is Chat-named.** `MODEL_EXTRA_BODY` is "merged into every chat-completions request" (`config.rs:53`) with reserved members (`wire.rs:20`): each wire needs its own reserved list (`input`, `store`, `instructions`, `previous_response_id`, `include` on Responses). `reasoning_wire` in a profile is meaningless off `chat`.
7. **The locked-model fallback is already a switch.** `ModelSwitch` (`crates/adam-llm-agent/src/conversation.rs:143`, set at `agent.rs:3140`) records `from`, `to`, `turn`; decision 5 widens it (wire, gateway, what was lost, the estimate) rather than adding a second record. `model-pick/v1` lives in `crates/adam-a2a-runtime/src/model_pick.rs` (the pick becomes the context key `vymalo.model`, `:25`) and `crates/adam-a2a/src/model_pick.rs`.
8. **Deploy.** The chart renders `MODEL_BASE_URL` at `deploy/coder/templates/statefulset.yaml:223` and has `modelBaseUrl`, `model`, `modelExtraBody`, `modelEchoReasoning` in `values.yaml`. `deploy/coder` is read by `vymalo/another-agentic-platform` (its parity goldens): adding `modelWire` rendered only when set changes nothing they render; say so in the pull request of W6 anyway.
9. **ADR 0066's tool state** (`Conversation::loaded`, `loaders`, `removed_tools`, `tools_appended`) keeps its meaning on `chat`; on Responses `tools_appended` stays empty for a load (the `additional_tools` item is the record, in the history), so nothing that reads `tools_appended` for cost may assume it.

## Slice status

| Slice | Status | Evidence |
|---|---|---|
| W0 | **built 2026-11-29** | `adam-model-http` (`crates/adam-model-http`): `HttpEndpoint::new` (`src/client.rs:87`) and `post` (`:195`) are what `OpenAiCompatible::send` was; `endpoint_id(prefix, base)` (`src/lib.rs:82`) takes the wire's prefix, chat keeps `openai` (`crates/adam-model-openai/src/lib.rs:119`), and `the_chat_completions_id_is_what_journals_already_hold` pins the id's bytes; the SSE framing and driver (`src/sse.rs`) are generic over `SseDecoder` (`:231`), which `Assembler` implements (`crates/adam-model-openai/src/sse.rs:12`, `DONE = "[DONE]"`); `from_http`, the problem types and `Retry-After` are `src/errors.rs`. `adam-model-testkit` (`crates/adam-model-testkit/src/lib.rs`): `WireFixture` (`:123`), `Answer` (`:42`), `model_client_conformance!` (`:163`), nine cases (text, streamed text, a tool call round trip, a streamed tool call, usage with cached tokens, a refusal complete and streamed, each failing status by class, the same input the same bytes), run over chat by `crates/adam-model-openai/tests/conformance.rs` (green; a fixture that sends `finish_reason: stop` for a refusal turns the two refusal cases red, seen 2026-11-29). The credential header is pluggable: `adam_model::StaticKeyHeader` (`crates/adam-model/src/credentials.rs:335`; `x-api-key` plus `anthropic-version`, test `a_key_header_of_the_wires_choice_replaces_the_bearer` `:847`) and `crates/adam-model-http/tests/headers.rs` proves the endpoint sends it with no `Authorization`. `adam-model-openai`'s `tests/*.rs` are not touched. |
| W1 | **built 2026-11-29**, `ProviderTurn` only | `Wire` (`crates/adam-model/src/types.rs:170`, closed: `Chat` default, `Responses`, `Anthropic`), `ProviderTurn.wire` and `.items` (`:223`), `is_bound_to(model, wire, endpoint)` (`:282`), `replay_items` (`:296`, the one place the rule is decided). `wire` is not written for chat and `items` not when empty, so a chat turn is the same bytes (and the turn signature of ADR 0068 and the golden in `crates/adam-core/tests/turn_signature.rs` do not move). Tests: `crates/adam-model/tests/provider_turn.rs` (an old turn literal and an old message round trip byte for byte; items in order; replayed to the same binding only; the property `encode_decode_render`), `crates/adam-model-openai/tests/provider_binding.rs` (a turn another wire produced, with items, never reaches a chat request; a chat turn still replays to its own binding). The chat client binds with `Wire::Chat` (`crates/adam-model-openai/src/wire.rs:491`) and stamps it (`src/lib.rs`, `echoed`). |

Dated notes on the plan (2026-11-29):

* The slice row of W1 says only `ProviderTurn`, and that is what was built. `ToolChoice`'s allowed set, `ToolSpec`'s fields and `Message::ToolsAdded` are W3's (the closed-enum additions, rule 3, are made there, and every host and store must fail to compile until it handles them). Nothing in W0 or W1 adds a variant to `Message`, `ToolChoice` or `Role`.
* "The signing hook" of W0 needed no code: signing is a `ModelCredentials` provider (`SignedRequests`, `crates/adam-model/src/signed.rs`), asked with the target and the exact bytes of `Post::body`, so it never was part of what the wire owned. W2 still adds the `/v1/responses` test to `bin/run-signer`.
* Complication 5 (journal size): W1 cannot measure a typical turn, because no wire yet writes `items`. The measurement and the stated bound move to W2, which is the first slice that produces them; until then the field is empty and not written.
* `Some(null)` in `ProviderTurn.reasoning` reads back as `None` (serde's `Option<Value>`): a provider's block is never `null`, and the property test excludes it; recorded here so nobody reads it as a W1 regression.
* The stale `path:line` of this page (`lib.rs:4`, `:401`, `:144`, `:196`, `:208-218`, `:523`, `:565`) are at `0558d5b1`, as the header says; W0 moved the HTTP out of `lib.rs` (the URL is built in `adam-model-http/src/client.rs`, the endpoint id in `adam-model-http/src/lib.rs:82`). `docs/reference/parity.md` still cites `adam-model-openai/src/lib.rs:NNN` for `with_credentials`, `with_extra_roots` and others: the names are unchanged, the lines are not.

## What each slice must prove, and how to check

* **W0**: `cargo nextest run -p adam-model-openai` with no test file changed; `node tools/docs-check/check-docs.mjs`. New crates get a README (rule 1) and `readme = "README.md"`.
* **W1**: an old journal fixture (a `ProviderTurn` without `wire` or `items`) decodes and renders the same bytes as before; Responses items are never sent to a request whose binding differs (model, endpoint or wire).
* **W2**: `model_client_conformance!` green on `responses` against wiremock; the live test (`ADAM_TEST_OPENAI_*`, `docs/reference/environment.md:384`) for one real call; a request has `store: false` and `include` with encrypted reasoning, and a second request carries the first's reasoning item byte for byte. Verify the *unverified* event names and the image-in-output question first.
* **W3**: `tests/prefix.rs` over three wires, asserting `tools` and `system` equal across all requests of a run, including after a tier change and a `load__group__*`; a deliberate failure (edit the array) seen red; `prompt_cache_diagnostics` logged when the provider returns it.
* **W4**: a switch of model on one gateway, of wire, and of gateway; the warning is emitted before the call (an ordering test), carries the last call's `cached_input_tokens`, and `MODEL_SWITCH_CONFIRM=on` parks the run.
* **W5**: the suite on `anthropic`; a `thinking` block with its signature round-trips through a tool call; changing a tool definition is not done by the run.
* **W6**: `deploy/coder/tests/render-check.sh` and the goldens unchanged for existing values; a new golden for `modelWire`; the compose mocks (`dev/`) answer `/v1/responses` and `/v1/messages`; `docs/reference/environment.md`, `docs/reference/parity.md`, `deploy/coder/README.md` and the `adam-upgrade` skill gain the variable and the default flip.
* **W7**: `bench/` (ADR 0048): the same task on each wire, with `cached_input_tokens / input_tokens` per call and cost; the result decides `MODEL_PROMPT_CACHE_KEY`'s default on `responses` and the text-delta path of decision 4.

## Amended 2026-11-29: the owner's answers

See the people page's amendment of the same date. For the slices:
* **W4**: `MODEL_SWITCH_CONFIRM` defaults to `on`; a chosen switch parks the run on a confirmation (the existing ask
  path) before the first call on the new binding; `off` warns and proceeds; the locked-model fallback never asks. Tests:
  a pick waits, a confirmation proceeds, a refusal keeps the old binding and journals it, `off` proceeds.
* **W3b** (new): the words a group load or a mode change adds (`ToolSource::appended_instructions`, the mode's prompt
  part) become an in-history record at the point of the change; `instructions`/`system` are fixed at the first call
  like `fixed_tools`; compaction folds them in. Proof: the prefix test with a group load and a mode change keeps the
  `instructions` bytes equal on Responses.
* **W5**: `ToolChoice::Allowed` renders as `auto` on Anthropic; the refusal enforces it.

## The production gateways, read 2026-11-29

The owner: *"We're using envoy ai gateway in front and aisix behind"*. Read from their own docs on 2026-11-29 (*verified*
where quoted; anything the docs do not say is *unverified* and needs a live probe):

* **Envoy AI Gateway**, now named Agent Router (`aigateway.envoyproxy.io` redirects to theagentrouter.ai; v1.3.0, 2026-11-18).
  `/v1/responses` is "✅ Fully Supported" with streaming, function calling and reasoning, for OpenAI and "Any OpenAI-compatible
  provider"; the v1.1 notes say it "accepts the built-in `tool_search` tool and `additional_tools`, preserves unknown tool
  types". Anthropic Messages is served at **`/anthropic/v1/messages`** (the prefix is configurable), not `/v1/messages`:
  W5 must make the path a setting. `/v1/files` is supported for the OpenAI schema; `/v1/batches` is not documented.
  `store`, `include`, `previous_response_id`, `background`, `allowed_tools`, `service_tier` and `prompt_cache_key` are not
  mentioned (*unverified*). Sources: theagentrouter.ai/docs/capabilities/llm-integrations/supported-endpoints,
  /files-api, /vendor-specific-fields, theagentrouter.ai/release-notes/v1.1, github.com/theagentrouter/agent-router/releases.
* **AISIX** (api7/aisix, Rust, v1.12.1, 2026-11-27). Serves `/v1/responses`, `/v1/chat/completions`, `/v1/messages`,
  `/v1/files`, `/v1/batches` (batches only for `openai` and `azure-openai` adapters) and `/passthrough/:provider/*`.
  **Responses is native only where the provider key declares a native surface** (the `openai` adapter by default;
  OpenRouter, Fireworks and DeepSeek when `apis.responses` is declared): "A request forwarded to a native Responses surface
  reaches the upstream unchanged." **Everywhere else it bridges to chat**, and the bridge drops `store`,
  `previous_response_id`, `service_tier`, `metadata`, `reasoning.summary`, keeps only the mode of `allowed_tools` ("the tool
  subset it names is dropped"), and `encrypted_content` "is never read". AISIX tags `encrypted_content` and response ids
  for multi-target models and removes the tags before forwarding. Sources: github.com/api7/aisix (README, releases),
  docs.api7.ai/ai-gateway/endpoints/responses-api.md, /openai-compatible-chat.md, /provider-passthrough.md,
  /providers/compatibility.md.

What this means for the slices:
* **The Responses wire is right for the OpenAI upstream and for providers declared native in AISIX.** For a bridged
  upstream (Together, DeepInfra, and any provider key without `apis.responses`), the model sees Chat Completions anyway:
  encrypted reasoning is lost and `allowed_tools` narrows nothing. The call-time refusal still enforces the tier (W3), so
  nothing opens; but the deployment should set `MODEL_WIRE=chat` for such a model, or declare the native surface in
  AISIX. W6 documents this per upstream.
* **W7 adds a live probe** (`tests/live.rs` of `adam-model-responses`, run against the real gateway pair): a reasoning
  turn whose encrypted item is replayed, an `allowed_tools` turn, an `additional_tools` turn, and `prompt_cache_key`, each
  checked by its effect (cached tokens, a refused tool not chosen), because the docs do not say.
