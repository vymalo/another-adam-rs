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
* The stream event names and the image question, checked in W2: see [Slice W2, the facts the parser was written from](#slice-w2-the-facts-the-parser-was-written-from).
* *Unverified*: that the production gateway forwards `store: false`, `include`, `allowed_tools` and `additional_tools` to the upstream unchanged.

## What complicates the plan

1. **The tier edits the array today.** *(W3, 2026-11-29: no longer; see the W3 row. The text below is the plan as it stood.)* `agent.rs:3881-3895` takes tools out of the request when the access tier hides them and records the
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
| W2 | **built 2026-11-29**, not yet selectable in a binary | `adam-model-responses` (`crates/adam-model-responses`): `ResponsesClient` (`src/lib.rs`, `ModelClient` at the `#[async_trait] impl`), `build_request` (`src/wire.rs`), `parse_response` and `Assembler` (`src/wire.rs`, the `SseDecoder` impl in `src/lib.rs`); endpoint prefix `responses`, path `/responses`, `Wire::Responses`. `tests/conformance.rs`: `model_client_conformance!`, nine cases green. `tests/wire.rs`: `an_encrypted_reasoning_item_goes_into_the_next_request_byte_for_byte`, `items_never_go_to_another_binding` (another model, another gateway, a chat-stamped turn, an unstamped one), `the_response_says_its_binding_and_the_call_its_item_id`, `incomplete_is_the_finish_reason_its_detail_names` (complete and streamed), `the_request_with_replayed_items_is_the_same_bytes_every_time`, `a_failure_in_a_stream_is_classed_by_its_code`, `a_stream_says_reasoning_text_and_calls_as_they_come`, `the_journal_size_of_a_turn_with_reasoning_is_bounded`. `bin/run-signer/tests/proxy.rs` `a_responses_request_is_signed_over_its_own_target_and_body`. `tests/live.rs` is written and **not run** (no key). `tools/tls-provider/check.sh` covers the crate. Nothing depends on the crate yet: `MODEL_WIRE` and the binaries are W6. |
| W3 | **built 2026-11-29** | The array is the run's own: `Conversation::fixed_tools` (`crates/adam-llm-agent/src/conversation.rs:684`) is written by the first model call (`Recorded.fixed`, `crates/adam-llm-agent/src/agent.rs`) and every later request sends it. `settle_tools` (`agent.rs:189`) decides a call from what the sources offer now: a tool the run does not have is an **addition**, a tool the sources stopped offering stays listed, what a source restricts leaves the allowed set. `additions_extend_array(wire)` (`agent.rs:140`, a closed match: a new wire fails to compile there) says where an addition goes: chat and Anthropic (until W5) extend the array and record `tools_appended` as before; Responses keeps the array whole. Either way the history records it, `Message::ToolsAdded` (`crates/adam-model/src/types.rs:369`), pushed in front of the answer like a report; `Conversation::added_tools` (`conversation.rs:1777`) reads them back. `ToolChoice::Allowed` (`types.rs:166`) is `allowed_tools` on Responses (`crates/adam-model-responses/src/wire.rs:196`) and `auto` on chat (`crates/adam-model-openai/src/wire.rs`, no member every gateway takes: the call-time refusal is the enforcement everywhere). `Message::ToolsAdded` is the `additional_tools` item on Responses (`wire.rs:260`) and nothing on chat. `ModelClient::wire()` (`crates/adam-model/src/client.rs:36`, default `Chat`, forwarded by `Arc`, `Profiled`, `Admitted`; `ResponsesClient` says `Responses`; `MockModel::with_wire`). `Withheld` has two kinds (`crates/adam-llm-agent/src/source.rs:295`, `:305`): `new` restricts (tier, mode, environment), `unlisted` does not offer (groups, removed members, a session's narrowing). A compaction folds the additions into `fixed_tools` and drops the records (`crates/adam-llm-agent/src/compaction.rs`, `apply`). Tests: `prefix.rs` `on_responses_no_byte_of_tools_moves_in_a_run_that_loads_attaches_and_lowers`, `on_chat_only_the_recorded_append_turns_differ_in_a_run_that_loads_attaches_and_lowers` (chat and Anthropic), `a_lost_commit_replays_the_array_and_the_additions`, `a_compaction_folds_the_added_tools_into_the_array`, `a_removed_tool_stays_listed_and_its_call_is_refused`, `a_state_written_before_the_fixed_array_decodes_and_writes_nothing_for_it`; `adam-model-responses/tests/wire.rs` `an_addition_is_an_input_item_and_a_restriction_is_an_allowed_set`; the chat wire's `a_tools_added_record_and_an_allowed_set_send_nothing_on_chat`; `adam-model` `a_tools_added_record_and_an_allowed_set_round_trip_and_older_messages_do_not_move`. Tests whose meaning changed (the tier used to take tools out of the request): `crates/adam-llm-agent/tests/withheld_tools.rs` (both), `compaction.rs` `a_task_loaded_tier_hide_removes_nothing` (was `..._is_permanent`) and `a_load_whose_tools_are_all_hidden_still_appends_them` (was `..._records_no_growth`), `context_and_sources.rs` `a_source_is_read_at_every_model_turn...` (a tool offered later is appended, no longer inserted by name), and `prefix.rs` `head()` no longer holds `tool_choice` (the tier moves it). |
| W6 | **built 2026-11-29** | `ModelConfig.wire` (`crates/adam-service/src/config.rs:1501`), read from `MODEL_WIRE` by `parse_wire` (`:1824`): unset or `responses` is `Wire::Responses`, `chat` is `Wire::Chat`, `anthropic` is a startup problem ("not built yet") and so is any other word; both binaries read it through `ModelConfig::parse`, so a problem is exit 78 with every other problem. `ModelConfig::client` (`:1731`) builds `ResponsesClient` or `OpenAiCompatible` from the one `credentials()` (`:1799`: device grant, injector, `SignedRequests` over either or over the key) with the CA roots, prompt cache key, context window, images, extra body and profiles; a hand-built `Wire::Anthropic` gets `HttpConfigError::UnsupportedWire` (`crates/adam-model-http/src/lib.rs:117`), class `Invalid`. Chat-only settings on `responses` are problems: `MODEL_ECHO_REASONING` (`:1701`), a profile's `thinking_budget` (`wire_refuses_profile_shapes`, `:1846`), and a chat-shaped member of `MODEL_EXTRA_BODY` (`parse_extra_body`, `:2191`, which also holds each wire's own reserved list). Chart: `config.modelWire` renders `MODEL_WIRE` only when set (`deploy/coder/templates/statefulset.yaml`, validated in `_validate.tpl`); `render-check.sh` "The model wire" checks (rendered, absent by default, absent on a control plane, a bad word, a clash with `extraEnv`) and every golden are unchanged (helm v4.3.2, the CI version: `render-check.sh` passes; the rendered chart equals the base commit's for the default, `control-plane`, `modelExtraBody` and run-pods values). Tests: `crates/adam-service/src/config.rs` `model_wire_defaults_to_responses_and_names_only_built_wires`, `a_setting_for_the_chat_wire_alone_is_a_problem_on_responses`, `a_thinking_budget_profile_is_a_problem_on_responses_only`, `the_client_speaks_the_wire_that_was_asked_for`; `crates/adam-service/tests/model_wire.rs` `the_responses_wire_carries_the_variables_in_its_own_shape` (path `/v1/responses`, `store: false`, `reasoning.effort` from a profile, `prompt_cache_key`, an extra-body member); `model_auth.rs` (the injector and the key on both wires); `bin/adam-agent/tests/binary.rs` `an_unbuilt_or_unknown_model_wire_exits_78_before_anything_starts`, `the_process_starts_on_each_model_wire_and_on_none`, `a_run_on_the_default_wire_talks_responses_to_the_gateway` (a streamed Responses run through A2A, end to end, against a wiremock that answers only `/responses`); `bin/adam-coder/tests/binary.rs` the same two start/exit tests; the existing binary tests pin `MODEL_WIRE=chat`. `dev/wiremock/mock-openai/mappings/responses.json` answers `POST /v1/responses` (text and stream; CI `ci.yml` smoke-tests both), `docker/coder/test/fake-model.py` answers both wires and the smoke scripts run `MODEL_WIRE=${MODEL_WIRE:-responses}`; compose pins `MODEL_WIRE: ${MODEL_WIRE:-chat}` for the scripted chat mocks. |

## Slice W2: the facts the parser was written from

*Verified 2026-11-29* in OpenAI's documentation (the Context7 mirror of developers.openai.com), each with its page. Written down before the parser, so the next reader can tell what the code assumes.

| Fact | Source |
|---|---|
| `POST /v1/responses`. `input` is a string or a list of items: `message` (`EasyInputMessage` with `role` `user`, `assistant`, `developer` or `system`, and `content` a string or typed parts `input_text`, `input_image`, `input_file`), `function_call` (`call_id`, `name`, `arguments` string), `function_call_output` (`call_id`, `output`), `reasoning` (`summary`, optional `encrypted_content`) | [create](https://developers.openai.com/api/reference/resources/responses/methods/create), [input items](https://developers.openai.com/api/reference/resources/responses/subresources/input_items/methods/list) |
| `input_image` has `image_url` (a URL or a base64 `data:` URL), `file_id` and `detail` (`low`, `high`, `auto`, `original`; default `auto`) | create |
| **`function_call_output.output` is a string or an array of `input_text`, `input_image` and `input_file`**: a tool result may carry images (checked on the item reference and the Conversations create body; the `/responses` input is the same item type, that last step is an inference) | [input items](https://developers.openai.com/api/reference/resources/responses/subresources/input_items/methods/list), [conversations create](https://developers.openai.com/api/reference/resources/conversations/methods/create) |
| `instructions` is the system (or developer) message; `tools` function shape is flat: `{type: "function", name, description, parameters, strict}`; `tool_choice` is `none`, `auto`, `required`, `{type:"function", name}` or `{type:"allowed_tools", mode, tools}` | create, [websocket create](https://developers.openai.com/api/reference/resources/responses/websocket-events) |
| **Omitting `strict` on a Responses function tool tries to normalise the schema into strict mode** (every property required, no additional ones) and falls back to non-strict only when it cannot; `strict: false` keeps best-effort calling. adam writes `strict: false` | [function calling](https://developers.openai.com/api/docs/guides/function-calling), [migrate](https://developers.openai.com/api/docs/guides/migrate-to-responses) |
| `reasoning.effort`: `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max` (not every model takes every one); `reasoning.summary`: `auto`, `concise`, `detailed`; `reasoning.context`: `auto`, `current_turn`, `all_turns` (new; `gpt-5.6` defaults to `all_turns`) | create |
| `max_output_tokens`, `store`, `include`, `prompt_cache_key`, `parallel_tool_calls` (default true; adam leaves it unset), `metadata` are request members. `include: reasoning.encrypted_content` "enables reasoning items to be used in multi-turn conversations when using the Responses API statelessly"; and since then reasoning items carry `encrypted_content` **by default** when `store` is false or under zero data retention, the `include` value "is still accepted for compatibility, but not required". adam keeps sending it | create, [reasoning](https://developers.openai.com/api/docs/guides/reasoning), [migrate](https://developers.openai.com/api/docs/guides/migrate-to-responses) |
| Stateless replay: send every returned output item back "exactly as returned" in the next `input` (the guide appends `first.output` items, then the next user message) | [deployment checklist](https://developers.openai.com/api/docs/guides/deployment-checklist), reasoning |
| When streaming, take the reasoning item from `response.output_item.done`, not `.added`: `encrypted_content` in `.added` "may be incomplete". The parser keeps the terminal `response.output`, and the `done` items when that is empty | [input items](https://developers.openai.com/api/reference/resources/responses/subresources/input_items/methods/list), [streaming events](https://developers.openai.com/api/reference/resources/responses/streaming-events) |
| `prompt_cache_retention` (`in_memory`, `24h`) is **deprecated** in favour of `prompt_cache_options.ttl` (`30m`, `12h`; `gpt-5.6` and later); `prompt_cache_options.comparison_response_id` asks for diagnostics. adam sends neither (an extra body may) | create |
| The response object: `status` (`completed`, `failed`, `in_progress`, `cancelled`, `queued`, `incomplete`), `error` (null or `{code, message}`), `incomplete_details.reason` (`max_output_tokens`, `max_messages`, `content_filter`, `steered`), `output` (items: `message` with `content` parts `output_text` or `refusal`, `function_call` with `id` (`fc_..`) and `call_id`, `reasoning`), `usage` | create, [reasoning](https://developers.openai.com/api/docs/guides/reasoning) |
| `usage`: `input_tokens`, `output_tokens`, `total_tokens`, `input_tokens_details.cached_tokens` and `.cache_write_tokens`, `output_tokens_details.reasoning_tokens` (included in `output_tokens`) | create, reasoning |
| **Stream events** (SSE `event:` line equals the payload's `type`): `response.created`, `response.in_progress`, `response.output_item.added` / `.done` (`item`, `output_index`), `response.content_part.added` / `.done`, `response.output_text.delta` (`delta`, `item_id`, `content_index`, `output_index`) and `.done`, `response.refusal.delta`, `response.function_call_arguments.delta` (`delta`, `item_id`, `output_index`) and `.done` (`arguments`), `response.reasoning_summary_text.delta` (`delta`, `summary_index`), `response.completed`, `response.incomplete`, `response.failed` (each carries `response`), `error` (`code`, `message`, `param`, `type`; the reference shows them nested under `error` for the WebSocket form and at the top level for the stream: the parser reads both) | [streaming events](https://developers.openai.com/api/reference/resources/responses/streaming-events), [websocket events](https://developers.openai.com/api/reference/resources/responses/websocket-events), create (the example stream) |
| The HTTP error body is `{"error": {"message", "type", "param", "code"}}`; `429` may carry `Retry-After`; `429` also covers quota (`insufficient_quota`), which is not a wait | [rate limits](https://developers.openai.com/api/docs/guides/rate-limits) |

*Unverified*, and handled defensively:

* `response.reasoning_summary_part.added` and its `summary_index` (the parser emits a blank line between summary parts when the index is above zero; without the member, none).
* `response.reasoning_text.delta` (raw reasoning text; read as reasoning when a gateway sends it).
* The codes of `response.error.code` beyond `server_error`, `rate_limit_exceeded`, `invalid_prompt`, `context_length_exceeded`: an `invalid_*` code is the request's (class `Invalid`), `context_length_exceeded` is `ContextLength`, a `rate_limit*` code is a rate limit, anything else is transient.
* That a gateway forwards `store`, `include` and an image in a `function_call_output` unchanged (the owner's gateway: ask).
* That `include: ["reasoning.encrypted_content"]` is accepted for a model that does not reason (the docs say the value is accepted; for a non-reasoning model it is not said).
* The size of `encrypted_content` (opaque, not documented).
* Whether a `function_call` input item needs its `id`: adam replays the whole item (as the guide does) and sends no `id` on the neutral render.

### Journal size (the measurement W1 moved here)

`tests/wire.rs`, `the_journal_size_of_a_turn_with_reasoning_is_bounded`, run on 2026-11-29 with a turn of one `reasoning` item (blob of N bytes), one `message` of 520 bytes and one call (a 38-byte argument object), the message as the client returns it and as the journal serialises it:

| Blob | Raw items | The stored turn | Bound asserted |
|---|---|---|---|
| 2 KiB | 2 932 B | 3 736 B | 3 997 B |
| 8 KiB | 9 076 B | 9 880 B | 10 141 B |
| 32 KiB | 33 652 B | 34 456 B | 34 717 B |

The bound the test asserts, and the number to design with: **stored turn <= raw items + neutral text + arguments + 512 B**; in these runs the turn is the items plus about 0.8 KiB (the text and the arguments are kept twice, once in the items and once as the neutral fields, plus the binding: model, endpoint, wire). The encrypted blob is the whole of the growth and is the provider's: its size per turn is not documented and was **not measured against the real API** (no key). The history budget (ADR 0088) counts text; whether it should count the blob is W3's question with the real size in hand.

Dated notes on the plan (2026-11-29):

* The slice row of W1 says only `ProviderTurn`, and that is what was built. `ToolChoice`'s allowed set, `ToolSpec`'s fields and `Message::ToolsAdded` are W3's (the closed-enum additions, rule 3, are made there, and every host and store must fail to compile until it handles them). Nothing in W0 or W1 adds a variant to `Message`, `ToolChoice` or `Role`.
* "The signing hook" of W0 needed no code: signing is a `ModelCredentials` provider (`SignedRequests`, `crates/adam-model/src/signed.rs`), asked with the target and the exact bytes of `Post::body`, so it never was part of what the wire owned. W2 still adds the `/v1/responses` test to `bin/run-signer`.
* Complication 5 (journal size): W1 cannot measure a typical turn, because no wire yet writes `items`. The measurement and the stated bound moved to W2 and are written there (2026-11-29, *Journal size* under *Slice W2*).
* `Some(null)` in `ProviderTurn.reasoning` reads back as `None` (serde's `Option<Value>`): a provider's block is never `null`, and the property test excludes it; recorded here so nobody reads it as a W1 regression.
* **W3 (2026-11-29), deviations and open points.**
  * *Mutations seen red* (each reverted): `settle_tools` returning the sources' current list instead of the fixed array (the Responses proof fails on `request.tools != requests[0].tools`); `additions_extend_array` answering `true` for Responses (the same test, on `tools_appended`); `Withheld::new` in `groups.rs` instead of `unlisted` (the group's tools appear in the first request); the compaction not folding (`a_compaction_folds_the_added_tools_into_the_array`).
  * *A run in flight at the upgrade* has no `fixed_tools`: its next call fixes the array from what the sources offer then (one change of the array, once). The skew rule (drain, then upgrade) already applies because of `Message::ToolsAdded`.
  * *`Withheld::new` changed meaning* from "take it out of the request" to "restrict": a `ToolSource` outside this repository that used it to hide a tool now shows it (and refuses the call). `Withheld::unlisted` is the old meaning. The session's `tools` / `deny_tools` are `unlisted`: they are constant for a round, so the array leaves those tools out from its first call.
  * *`removed_tools` and the tier*: `Conversation::note_tier_withheld` is gone: a task-loaded member the tier hides is no longer removed for the run (ADR 0066's second-pass rule), because nothing can be inserted into a fixed array. `carried_tools` is still written, nothing reads it for the growth any more.
  * *Continuation*: `fixed_tools` is carried, so the cache of a conversation holds across two runs; `Message::ToolsAdded` records a bounded carry drops are added again by the new run.
  * *Not built*: `prompt_cache_diagnostics` is neither requested nor logged (it needs the previous response id threaded into `prompt_cache_options.comparison_response_id`: W7's measurement, or W6); the claim "diagnostics never say `tools_changed`" is therefore *unverified*, the proof is the byte equality of `tools`. The text-delta and generic `call_tool` path is not built, as the ADR says (opt-in after the bench). `reload_tools` is not built: the thread-tools source and the groups were the only producers of additions and both go through `settle_tools`.
  * *Open, closed by W3b (2026-11-30): `system` still grew.* A group's words (`appended_instructions`) and a mode's words follow the system prompt when they apply, which on Responses changes `instructions`, the head of the prompt, and costs the cache of the whole input. The owner's decision covers tools only; moving those words into a `developer` input item (the same record, at the point of the load) is the natural next step and is not done.
  * *Export*: an `adam-export` record's `tools` come from the recorded request, which on Responses lacks the tools added later; `Message::ToolsAdded` is exported as a system message "Tools added: ..." so a sample keeps the positions of its history.
  * *Anthropic seam*: `additions_extend_array` (`agent.rs:140`) and `ToolChoice::Allowed` (chat renders it `auto`; Anthropic's `tool_choice` change invalidates the messages cache, so W5 should keep the choice `auto` and rely on the call-time refusal, or accept that cost) are where W5 plugs in `defer_loading`.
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

* **W6 (2026-11-29), deviations and open points.**
  * *A profile's `reasoningWire` is refused on `responses` only for `thinking_budget`.* The ADR says any `reasoningWire` is exit 78 off `chat`, but a profile cannot declare `reasoningEfforts` without a `reasoningWire` (`profiles.rs`, "reasoning efforts need a reasoning wire"), so refusing all three would make the typed level impossible on the default wire. `reasoning_effort` and `reasoning_object` are accepted and mean "the level is declared"; on `responses` the level goes to `reasoning.effort` whichever is named. `thinking_budget` has per-level token budgets that nothing sends there, so it is the one refused. A later slice may give a profile a wire-neutral way to declare levels.
  * *`MODEL_EXTRA_BODY` chat-only list* (`reasoning_effort`, `max_tokens`, `max_completion_tokens`, `stream_options`, `thinking`, `messages`) is my choice of what a Responses request cannot carry; it is not from the ADR or a provider's page (*unverified* for each: a gateway may accept some).
  * *Open owner question 3, as assumed:* the binary defaults to `responses` while the chart renders nothing unless `modelWire` is set, so a chart value file that does not name the wire changes behaviour with the image, not with the chart. The chart cannot warn about it; the release notes, `adam-upgrade` and `adam-coder-deploy` say so.
  * *`prompt_cache_diagnostics`* is still not requested (W7).
  * *No `/v1/messages` mock*: the W6 row names one; it waits for W5 (the Messages path must be a setting there, ADR table).
  * *The mocks and the tests moved to Responses (2026-11-29, the owner's rule, human page's amendment)*: `dev/wiremock/mock-openai/mappings/*` answer `POST (/v1)?/responses` only (the scripts match `$.instructions`, `$.input[0].content` and `function_call_output`; streams end in `response.completed`), `crates/adam-model-responses/tests/wiremock_compose.rs` plays every script both ways, the wiremock tests of `adam-coder`, `adam-agent`, `adam-a2a-runtime`, `adam-llm-agent` and `adam-model-oauth` use `ResponsesClient`, `compose.yaml` pins no wire, and `crates/adam-core/tests/fixtures/request-signature/v7-responses-turn-signature.json` signs a `/v1/responses` request. Not moved: `bench/` (W7), `bin/run-signer` tests (path-agnostic proxy), the unit tests of `adam-model-openai`.
  * *The chart has no `values.schema.json`*; `_validate.tpl` is its schema, and it validates `modelWire` (responses, chat, anthropic).
  * *Live run*: none (no key). `tests/live.rs` of `adam-model-responses` is still not run.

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

## W3 fix (2026-11-29): the stored tools keep their bytes on PostgreSQL

CI's `conformance (5.0)` on the W6 branch failed three `sessions` cases on the PostgreSQL arm only
(`postgres::a_session_report_keeps_the_prefix`, `reports_during_a_turn_keep_the_prefix`,
`the_specs_are_byte_stable`): the tools array of a resumed run had the same bytes in another key order. PostgreSQL keeps
run state, the journal and body messages as `jsonb`, and `jsonb` re-orders object keys (shorter keys first, then by
bytes), so a `ToolSpec.parameters` object written in the run's order came back in `jsonb`'s. MongoDB and SQLite keep the
order, which is why only that arm failed. Before W3 no tools were stored; W3 stores them in three places.

The fix writes each stored tool's `parameters` as JSON **text**: `adam_model::stored_tools` (and `stored_tools::optional`)
in `crates/adam-model/src/types.rs`, applied to `Message::ToolsAdded::tools`, `Conversation::fixed_tools`
(`crates/adam-llm-agent/src/conversation.rs`) and the model-call step's `fixed` and `added` (`Recorded` in
`crates/adam-llm-agent/src/agent.rs`). Reading accepts an object as well. `ToolSpec`'s own serde (requests, recorded
request blobs) is unchanged.

Tests: `adam-model` `a_stored_tool_keeps_its_bytes_through_a_store_that_reorders_keys` (re-orders as `jsonb` does and
asserts the stored `parameters` is text; red with the attribute removed, also in a build without `serde_json`'s
`preserve_order`, where map order alone hides the bug) and `a_stored_tool_reads_parameters_written_as_an_object`; the
three `sessions` cases above pass on PostgreSQL 18, MongoDB 8.0 and memory locally. The first two places alone were not
enough: the journal step is replayed on resume, so the fix covers all three.

## Slice W5 built (2026-11-29): the Anthropic Messages wire

`adam-model-anthropic` (`crates/adam-model-anthropic`), not selectable in a binary (W6). `Wire::Anthropic` already existed (W1), so no
variant is added and nothing breaks: every closed match already handled it (`additions_extend_array`, `agent.rs:140`).

**Where.** `AnthropicClient` (`src/lib.rs:206`), `ModelClient` impl (`:472`, `wire()` answers `Wire::Anthropic`, `provider()` `anthropic`).
Request: `build_request` (`src/wire.rs:47`), `tools` (`:232`, the breakpoint on the last tool the run started with, `defer_loading` for a tool a
`Message::ToolsAdded` names, only with `with_tool_search`, `lib.rs:376`), `tool_choice` (`:285`, `Allowed` is `auto`), `messages` (`:318`, replay through
`ProviderTurn::replay_items(model, Wire::Anthropic, endpoint)` at `:341`, the last non-thinking block takes the messages breakpoint),
`reasoning_members` (`:136`). Response: `parse_message` (`:457`), `usage` (`:544`), `error_event` (`:587`), `refine_http_error` (`:572`), the
stream `Assembler` (`:622`), which ends at `message_stop` and reads the assembled blocks with `parse_message`. The path is a setting
(`AnthropicConfig::path`, `/messages`, appended to a base URL that carries its prefix: `…/anthropic/v1` for Envoy AI Gateway); the key is `x-api-key`
(`AuthStyle::ApiKey`) or a bearer (`AuthStyle::Bearer`), and `anthropic-version` rides as a default header (`lib.rs`, `AnthropicClient::new`) so any
credential provider, a signer included, leaves it alone. `StaticKeyHeader` (W0) is what sends the key.

**Gates, and how each is proven** (`crates/adam-model-anthropic/tests`):

| Gate | Test | Seen red |
|---|---|---|
| the suite | `conformance.rs`: the nine cases of `model_client_conformance!` | |
| a thinking block with its signature survives a tool round trip | `wire.rs` `a_thinking_block_with_its_signature_survives_a_tool_round_trip`, complete and streamed: the second request's assistant blocks are equal to `ProviderTurn::items`, the signature and the `redacted_thinking` block included, thinking first; `thinking_goes_to_its_own_binding_only`: another alias or another endpoint renders neutral, no signature on the wire | with the replay disabled (2026-11-29) |
| a deferred tool keeps the cache | `a_deferred_tool_keeps_the_cache`: the tools of request 1 are byte-equal in request 2, the breakpoint did not move, the new tool has `defer_loading` and no `cache_control`, `system` and the first message are equal; `without_tool_search_…` pins the cost when there is no search tool | with `defer_loading` not written (2026-11-29) |
| restriction by refusal | `the_tool_choice_is_auto_for_an_allowed_set_and_the_rest_are_the_apis`: `Allowed` and `Auto` are the same bytes | |
| cache order | `the_request_is_the_messages_shape_with_the_breakpoints_in_cache_order` (tools, system, messages) | |
| gateway path and bearer | `a_gateway_with_a_bearer_and_a_prefix_is_a_setting` (`/anthropic/v1/messages`) | |
| errors, usage, stop reasons | `an_error_event_is_classed_from_its_type`, `http_statuses_follow_…`, `usage_adds_the_cache_parts_…`, `the_stop_reasons_are_finishes`, `a_stream_cut_before_message_stop_…`, `a_streamed_call_with_arguments_that_are_not_json_…` | |

**Facts** are listed, with the page each came from, in the crate README ("Facts the wire rests on"): all *verified 2026-11-29* from platform.claude.com
(versioning, streaming, thinking, effort, prompt caching, tool use with prompt caching, tool search, handle tool calls, handling stop reasons, errors),
read with a fetch of each page. *Unverified*: the wording of a context overflow (`prompt is too long`: the reference does not quote it), that the production
gateways forward `thinking`, `output_config`, `cache_control` and `defer_loading`, that a deferred tool called in a history rendered without its raw
blocks is accepted, and the cache effect on the live API (no live test: none was run, no key; W7 measures it).

**Decisions that were mine, to check.**

* *Where an addition goes on Anthropic.* `additions_extend_array` stays `true`: the loop sends the added tool as a **suffix of the array** and records
  `Message::ToolsAdded`. The client reads the record and, **only when it has a tool search** (`with_tool_search`, off by default because the search tool is
  part of every request's tools and is a model-dependent choice), marks those tools `defer_loading`. Without it the suffix costs the system and messages
  cache once, like chat. The loop still records `tools_appended` for such a turn, which with a tool search overstates the cost: not changed (the loop does not
  know the client's setting).
* *Tool-search blocks.* `server_tool_use` and `tool_search_tool_result` blocks are kept in `items` and replayed; they have no neutral form, so on another
  binding the model searches again.
* *Reasoning levels.* A request's level is `output_config.effort` (`minimal` is `low`: the API has no lower), `none` is `thinking: disabled` (the newest
  models refuse that at high effort or in some modes: the API says so with a `400`; `with_extra_body` is the escape hatch), and a profile on the
  `thinking_budget` wire is `thinking: enabled` with its budget. A profile's other two reasoning wires are ignored on this wire, as on Responses.
* *`max_tokens`* is required by the API: the request's cap, else `DEFAULT_MAX_TOKENS` (16384, a setting).
* *`anthropic-version`* defaults to `2023-06-01`, not the newest `2026-10-21`, which rejects `temperature` and `top_p`.
* *`pause_turn`* is `FinishReason::Other`; a server-tool loop is not resumed (no server tool but the search is sent).
* *The endpoint id* is `anthropic:` plus the fingerprint of the base URL; the path is not in it.
* *Not built:* `disable_parallel_tool_use`, citations, a `tool_reference` returned by a custom search tool, the beta headers (a gateway's or the API's
  are `extra_headers`), a second rolling breakpoint for histories longer than the 20-block look-back, a live test.

**What W6 must add for `anthropic`**: `MODEL_WIRE=anthropic` selects `AnthropicClient` in `crates/adam-assembly` (and the two binaries' builders) with
`MODEL_BASE_URL`, the key as `AuthStyle::ApiKey` (or a bearer through a setting), a setting for the path (Envoy's prefix is in the base URL, so none is
required) and for `anthropic-version`; `MODEL_ECHO_REASONING` and a profile's chat-only `reasoningWire` are exit 78 on it; the chart value `modelWire`
allows `anthropic`; `docs/reference/environment.md` and the compose mock for `/v1/messages`; `tools/tls-provider/check.sh` already lists the crate. A switch
to or from this wire is W4's warning: the thinking is lost, the cache is lost.

## Slice W5/W6 follow-up built (2026-11-29): `MODEL_WIRE=anthropic` is selectable

`ModelConfig::client` (`crates/adam-service/src/config.rs`) builds `AnthropicClient` for `Wire::Anthropic` from the same `credentials()` as the other two wires
(the key is `StaticKeyHeader("x-api-key")`, or a bearer with `MODEL_ANTHROPIC_AUTH=bearer`; the injector, the device grant and the signed requests wrap either),
the CA roots, context window, images, extra body and profiles. The base URL carries the gateway prefix (`…/anthropic/v1`); the path stays `/messages` and is
not a setting (the W5 note said none was required). New variables: `MODEL_ANTHROPIC_AUTH` (`x-api-key` default, `bearer`) and `MODEL_ANTHROPIC_VERSION`
(`2023-06-01` default); both are startup problems on another wire (`parse_anthropic`), as are an unknown auth word or a version that is not a plain word.
C2 rows: `model.anthropic.auth`, `model.anthropic.version` (`crates/adam-service/src/keys.rs`).

**Deviations from the W5 notes, to check.** `MODEL_ECHO_REASONING` and a chat-shaped `MODEL_EXTRA_BODY` (`reasoning_effort`, `max_completion_tokens`,
`stream_options`) are exit 78 on this wire, as written. A profile whose `reasoningWire` is `thinking_budget` is **accepted**: it is this wire's own `thinking`
shape (`crates/adam-model-anthropic/README.md`), so refusing it would make a documented feature unreachable; the other two words stay accepted, as on
Responses. `thinking` in `MODEL_EXTRA_BODY` is accepted for the same reason. Tool search and a fixed `thinking` (`with_tool_search`, `with_thinking`) are **not**
settings in this slice. Tests: `config.rs` `the_anthropic_settings_parse_and_fit_their_wire_only`, `a_setting_for_another_wire_is_a_problem_on_anthropic`,
`the_client_speaks_the_wire_that_was_asked_for`; `crates/adam-service/tests/model_auth.rs` `the_anthropic_wire_posts_messages_with_the_chosen_key_header` (path,
`x-api-key` or bearer, `anthropic-version`, the injector); `model_wire.rs` `the_anthropic_wire_carries_the_variables_in_its_own_shape`;
`bin/adam-agent/tests/binary.rs` `a_run_on_the_anthropic_wire_talks_messages_to_the_gateway` (needs PostgreSQL 18, **not run locally**: only 16 here) and
the 78 and start tests of both binaries. Chart: `config.modelAnthropicAuth`, `config.modelAnthropicVersion` (`deploy/coder`, rendered only when set).

## Slice W4 built (2026-11-29): a switch of model, gateway or wire

**Where.** `crates/adam-llm-agent/src/switch.rs` (the types, `classify`, `warning`, `question`), `LlmAgent::switch_gate` (`agent.rs`, called at the head of `model_turn`, before the request is built), the answer in `absorb_inbox` (the branch on `pending_switch`), the decision step in `step_unsigned` after the inbox is absorbed. `last_call` is set after `count_tokens` in `model_turn`. `ModelClient::endpoint()` (`adam-model/src/client.rs`) is new and defaulted; the three real clients answer `http.endpoint()`. `SwitchConfirm` is in `adam-model` (`switch.rs`) so `adam-service` can hold it without a dependency on the loop. Plumbing: `ModelConfig::switch_confirm` (`MODEL_SWITCH_CONFIRM`, key `model.switch_confirm`, default `on`), `Assembly::model_switch_confirm`, `CoderSettings::model_switch_confirm`, `WorkerParts::switch_confirm`.

**Decisions taken where the ADR was silent.**
* The values are `on` and `off` only (the ADR lists those); `off` warns and proceeds. No third `warn` word.
* Kinds: wire differs, else both endpoints known and differ (a client that does not say its endpoint is never a gateway switch), else the alias differs. Origins: `Pick` (the context names the new alias), `Fallback` (`ModelSwitch` matches), `Config` (anything else, i.e. the deployment changed since the last call). A `Config` switch asks too: the cost is the same and a person is there.
* Asked only when `approvable` (a person can answer; no schedule firing, no session round without a person) and the person's or the deployment's gateway/wire choice is behind it: not for `Fallback`, and not for a `Config` switch of the model alone (the continued run that goes back to the agent's own model after a fallback, or an operator's new default `MODEL`): those are told. Found by `adam-engine`'s `a_model_picked_after_the_switch_is_refused_and_the_next_run_starts_on_the_agents_own`, which the first version of the gate stalled.
* The question is `PendingWait::Question` with the tool name `adam.model-switch` and the call id `switch:<turn>:<n>`; no call is owed and no tool step is ended (`asked` skips it). The yes words are `approves` (the hook-approval words). Any other answer is a refusal.
* **A refusal keeps the old model** when it is still served (`serves`: the agent's own, a choice or the fallback): `Conversation::model_hold` makes `live_model` answer the old alias while the context still names the refused one; a later message that names another model lifts it. When the old binding is gone (another gateway or wire since the last call) the run **fails** with a message naming both models (the ADR says "keeps its binding"; there is no binding to keep, so ending is the only honest answer).
* Journal: the notice is the step `switch:<turn>:<n>` (its closure emits the step and the `input_required` event, so a recorded step is never emitted again), the answer is `switch:<turn>:<n>:decided`; the record also sits in `Conversation::switches`. A continued run carries `last_call` and `model_hold` (a pick in the next run is a switch against the conversation's last call).

**Not covered (stated limits).**
* A compaction summary is a model call; on a configuration change (new gateway or wire after a restart) it can go to the new binding before the next turn's notice. A pick takes effect after the summary (the context is merged after it), so a pick is covered.
* The `caches` figure is the last call's `cached_input_tokens`; it is `None` for a provider that does not report it, and the warning then omits it. The cost in money is not estimated.
* `MODEL_PROMPT_CACHE_KEY` and the Responses `previous_response_id` do not exist, so there is no other state to drop.

**Proof.** `crates/adam-llm-agent/tests/model_switch.rs`: another model waits for a yes and the notice precedes the call (a model wrapper records, at each call, whether the notice is already in the sink); a no keeps the old model; `off` warns and goes on; another gateway and another wire after a restart over the same store; a no that ends a run that cannot stay; no earlier call is no switch; the fallback never asks; a lost commit neither tells nor asks twice and calls the model once per turn. `crates/adam-service/src/config.rs` `model_switch_confirm_is_on_by_default_and_takes_on_or_off`; `bin/*/tests/config_table.rs` (the sample `MODEL_SWITCH_CONFIRM=off`).

## Slice W3b built (2026-11-30): the words of a group and a mode are in the history

The owner's answer of 2026-11-29 ("Move into history") for the words, as it was for the tools.

**Where the words lived.** `instructed` (`crates/adam-llm-agent/src/source.rs`) joined the sources' `instructions` and then their `appended_instructions` and `offered_by` (`agent.rs`) spliced the text into `request.system` at every call: a mode picked by a message (`ModeSource::instructions`, `crates/adam-assembly/src/modes.rs`) edited the middle of the prompt, a loaded group (`appended_instructions`) its end. On Responses either moved `instructions`, the head of the input, and cost the cache of everything.

**Where they live now.** `instructed` returns the parts. `settle_words` (`agent.rs`) decides a call: the first call (or the first after the agent's own text changed) fixes the prompt, `Conversation::fixed_system` (`FixedSystem`, `conversation.rs`: `text`, `base_len`, `words`); every later call sends `text` byte for byte and compares the parts now with `words`. A difference is `Message::WordsAdded { text }` (`crates/adam-model/src/types.rs`): the lead-in "Instructions added during this run. ..." and the new parts, and, for a part that stopped applying, "These instructions no longer apply:" and its first line. The record is pushed after `ToolsAdded` and before the answer (in the request and, in the transition, in the history), and `fixed_system.words` is updated with it, so an answer that did not read a message that arrived leaves both for the next call. The journaled step carries `Recorded.fixed_system` and `Recorded.words`, so a replay after a lost commit decides the same.

**Per wire.** Responses: `{"type":"message","role":"developer","content":[{"type":"input_text",...}]}` (`adam-model-responses/src/wire.rs`). Chat: a `user` message (`adam-model-openai/src/wire.rs`; not a second `system`, which gateways and chat templates treat differently when it is not first). Anthropic: a text block of the user turn after the tool results (`adam-model-anthropic/src/wire.rs`, `push_turn`), after the cache breakpoint of `system`. `adam-export`: a `System` message.

**Stored form.** A string, a byte length and a list of strings: no JSON object whose bytes matter, so `jsonb` key reordering cannot move a byte (`adam-model` `a_words_added_record_round_trips_through_a_store_that_reorders_keys`). `fixed_system` is skipped while `None`; a state written before decodes.

**Compaction.** The summary request sends the fixed prompt (the records are in the history it carries; a journal with no fixed prompt is asked as before). `compaction::apply` folds the words in force into the prompt (`Conversation::fold_added_words`) and drops the records; the cache is rewritten there anyway. A continuation carries `fixed_system`.

**Breaking.** `Message::WordsAdded` (closed enum: every `match` fails to compile until handled; this repository's were `adam-llm-agent` (history, images, signing), `adam-export`, `bin/adam-coder` and four tests) and `Conversation::fixed_system`. A binary older than this cannot read a journal that holds a record: drain, then upgrade. A run in flight at the upgrade has no `fixed_system`: its next call fixes the prompt (one change, once).

**Proof.** `crates/adam-llm-agent/tests/prefix.rs`: `on_every_wire_a_mode_and_a_load_move_no_byte_of_system` (Responses, chat and Anthropic: `system` equal at four requests, the records in the order they came, the earlier ones a prefix, the take-back record, `tools` equal on Responses and the first array a prefix on the others), `a_lost_commit_replays_the_words_and_the_system` (a commit lost at each of three calls, each change recorded once), `a_compaction_folds_the_words_in_force_into_the_system`, `a_state_written_before_the_fixed_prompt_decodes_and_writes_nothing_for_it`. **Seen red** with `settle_words` sending `FixedSystem::first(base, parts)` on a later call (five tests failed: these four's first three, `a_load_appends_to_a_prompt_another_source_already_grew`, `on_responses_no_byte_of_tools_moves_...`), then reverted. Wire tests: `adam-model-responses/tests/wire.rs` `words_added_are_a_developer_message_at_their_place_and_instructions_do_not_move`, `adam-model-anthropic/tests/wire.rs` `words_added_are_a_user_block_after_the_results_and_move_nothing_before`, `adam-model-openai/src/wire.rs` `words_added_are_a_user_message_and_the_system_does_not_move`.

**Tests whose meaning changed.** `prefix.rs` `a_load_appends_to_a_prompt_another_source_already_grew` (the prompt used to grow by a suffix at the load; it is now byte-identical and the group's words are the last record) and `on_responses_no_byte_of_tools_moves_in_a_run_that_loads_attaches_and_lowers` (`system` is now the first call's bytes at every request, not only `tools`); both say so in their comments.

**Not covered, stated limits.** The prefix tests run on `MemoryStore`; no store arm exercises the record. The PostgreSQL and Redis containers were down when the store-backed `adam-assembly` suites ran (see the report), so the three DB arms are *unverified* for this slice. Which mode words are given at a first call that is itself in a non-default mode: they are in the prompt (the first call's parts), as before. A mode that leaves and returns re-adds its words as a new record.
