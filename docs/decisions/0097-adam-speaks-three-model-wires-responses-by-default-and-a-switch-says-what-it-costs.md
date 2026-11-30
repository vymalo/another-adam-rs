# 0097. Adam speaks three model wires, the Responses API by default, and a switch of model or gateway says what it costs

Status: **Accepted** (2026-11-29). The owner decided on 2026-11-29:

> *"Adam should support fully the latest OpenAI's Response API then first. Take it as a task"*
>
> *"Our gateway in prod talks responses API, Anthropic and Chat completion. We can write an adapter for each for adam and let the end developer while configuring the gateway, choose the correct setup for him. Well default to responses api."*
>
> *"I think that those setup would be tricky, because if a user decides to change the model mid-work, e.g from one model to another on the same gateway, or worse on a different gateway which will force a total recalculation of the payload to send, cache is lost. So we need to warn end-users if they do try that."*

Earlier the same day, on the tool list and caching, the owner proposed to *"keep the reload_tools, and append a list of tools added or tools removed … changing from one access level or mode change to another is just the system restricting access to the tools themselves, not the model; the model then is not even informed"*, and said *"the dynamic approach with a threshold looks like a good plan if we use smart models behind. I'm [not] sure all models are smart enough after some turn (with a high memory usage)"*. Decision 3 folds both in.

The evidence (`path:line` of today's model layer, the OpenAI and Anthropic facts with their sources, the gates, what complicates the plan) is the agent page:
[0097, the evidence](../../.agents/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md).
Names marked *proposed* are not final until their slice lands.

## Context

Adam's model layer speaks one API: Chat Completions, OpenAI's 2023 shape, with gateway extensions bolted on
(`reasoning_content`, `thinking`, Gemini's `thought_signature`, `prompt_cache_key`). OpenAI's current API is
Responses, and its own guide says it is better in the ways adam needs (*verified 2026-11-29*,
[migrate to Responses](https://developers.openai.com/api/docs/guides/migrate-to-responses)):

| What | Chat Completions (today) | Responses |
|---|---|---|
| Reasoning with tools | from GPT-5.4 on, **tool calling is not supported with a `reasoning_effort` other than `none`** | supported; reasoning items travel with the turn |
| Reasoning between turns | text only, and only if the gateway echoes it | typed `reasoning` items, `reasoning.encrypted_content`, stateless with `store: false` |
| Cache hits | baseline | "40% to 80%" better cache utilisation in OpenAI's internal tests |
| Tool list changes | edit the array, the cache ends there | `allowed_tools`, `tool_choice: "none"`, `additional_tools`, tool search: the list stays stable |
| Cache diagnostics | none | `prompt_cache_diagnostics` names the reason (`tools_changed`) |

The production gateway talks all three wires (Responses, Anthropic Messages, Chat Completions). Each has its own
cache rule, so a change of wire, gateway or model is a change of cache, and the end user should hear it before it
costs them.

## Decision

1. **Three wire adapters behind `ModelClient`, one crate each, Responses the default.**

   | Wire | Crate | Endpoint | Status |
   |---|---|---|---|
   | `responses` (default) | `adam-model-responses` (*proposed*, new) | `POST {base}/responses` | new |
   | `anthropic` | `adam-model-anthropic` (*proposed*, new) | `POST {base}/messages` | new |
   | `chat` | `adam-model-openai` (kept, name unchanged) | `POST {base}/chat/completions` | today's |

   One crate per wire, because each has its own request, SSE events, errors and cache rules and none should be able to
   break another's tests; a host that talks one wire links one. What they share (HTTP, credentials, CA, timeouts,
   status-to-error mapping, SSE framing) moves first into `adam-model-http` (*proposed*, slice W0), so no wire copies
   it. A new `adam-model-testkit` (*proposed*) holds `model_client_conformance!`: one suite (text, tool call, parallel
   calls, streaming equals non-streaming, usage with cached tokens, refusal, the error classes, reasoning round trip,
   image in, the signature header) that every wire passes against wiremock (rule 2).
   The developer picks the wire per gateway: **`MODEL_WIRE=responses|anthropic|chat`** (*proposed*), chart value
   `modelWire`; unset means `responses`; anything else is exit 78. The other settings (`MODEL_BASE_URL`, `MODEL`,
   `MODEL_AUTH`, profiles) keep their meaning; a setting that only fits one wire (`MODEL_ECHO_REASONING`, a profile's
   `reasoningWire`) is exit 78 on another wire, never ignored.

2. **The types round-trip typed items; the history stays wire-neutral.** `Message` keeps its shape. `ProviderTurn`
   (already bound to a model alias and an endpoint, already dropped on a switch) gains the **wire** in its binding and
   `items`: the provider's output items of the turn, value for value, in order (Responses: `reasoning` with
   `encrypted_content`, `message`, `function_call`; Anthropic: `thinking` blocks with their signatures). A call's item
   id is kept beside its `call_id` in `ToolCall::opaque`. A request to the same binding replays the raw items; to any
   other it renders the neutral fields (text, tool calls, results), so a switch loses reasoning and nothing else.
   `Usage` already has `cached_input_tokens`, `reasoning_tokens`, `cache_write_input_tokens`; a refusal is its text and
   `FinishReason::ContentFilter`. The request is a pure function of the journal, so a replay reproduces the same bytes,
   and the prefix test of ADR 0044 runs over every wire.
   **Stateless by default**: `store: false`, `include: ["reasoning.encrypted_content"]`, no `previous_response_id`. The
   journal is the truth (rule 5), a run resumes on any worker and any gateway, nothing depends on the provider keeping
   state, and zero data retention works. `previous_response_id` is not built; it could be an option later, and `instructions`
   are not carried over with it, which is one more thing a chain would have to get right.

3. **Full Responses support.** In scope: streaming and non-streaming; function tools; `tool_choice` including
   `allowed_tools`; `parallel_tool_calls`; reasoning effort and summary; encrypted reasoning; `prompt_cache_key`
   and retention, and the cache diagnostics (logged, never decisive); `additional_tools`; images in; `max_output_tokens`;
   usage with cached and reasoning tokens; refusals and error events; `text.format` only when a tool needs it. Out, each
   with its reason: hosted tools (`web_search`, `file_search`, `code_interpreter`, remote MCP), because adam runs its
   own tools in its own sandbox and MCP under the deployment's rule; the Conversations API and `previous_response_id`, because the journal is the state;
   audio and video, because nothing needs them; background mode, because the runtime already parks and resumes.

4. **The tool list never changes inside a run.** The array of the first call is the run's array, and the run never
   edits it:

   | Event | Responses | Anthropic | Chat Completions |
   |---|---|---|---|
   | access tier or mode narrows the tools | `allowed_tools`; the list is unchanged and the model is not told | the call is refused when it is made | the call is refused when it is made |
   | tools are added (`load__group__*`, `reload_tools`, a server attached) | an `additional_tools` item in the history | `defer_loading` and a tool reference where usable, else appended | appended to the array: one full re-read, recorded in `tools_appended` |
   | a tool is removed | stays listed; its call is refused | same | same |

   The history records an addition as it happens (`Message::ToolsAdded`, *proposed*, a new variant of the closed enum:
   every host and store must handle it, rule 3), so the same history renders on any wire. A **text delta** with a generic
   `call_tool` instead of a real tool is opt-in per model, only after the bench shows the model uses late-described tools
   (ADR 0048): weaker models may not. At a compaction the added tools fold back into the array, because the prefix is
   rewritten there anyway.

   *Built 2026-11-29 (slice W3).* A source says whether it **restricts** a tool (the tier, a mode: the tool stays in the
   array, the model is not told, a call is refused) or **does not offer** it (a group not loaded, a removed member: it is
   left out of the first array). *Built 2026-11-30 (slice W3b).* A group's words and a mode's words follow the same
   rule: the system prompt of a run is the bytes of its first call, and the words that come later are a record in the
   history (`Message::WordsAdded`), sent by each wire as an input item that does not move the prompt. A compaction folds
   them into the prompt. A binary older than this cannot read a journal that holds one: drain, then upgrade. The
   evidence is the agent page.

5. **A switch of model, gateway or wire warns, and proceeds.** A switch is: a message that picks another model
   (`model-pick/v1`), a continued run whose model, gateway or wire differs from the last call's (a configuration
   change), or the locked-model fallback (ADR 0067). Same gateway, other model: the cache is lost (it is per model),
   and across model families so is the persisted reasoning. Another gateway or wire: the payload is rendered anew from the
   journal and nothing is reused. Before the first call on the new binding the run says so, as a status part of the
   task under the `model-pick/v1` extension (*proposed*): from, to, which of cache and reasoning are lost, and the cost,
   estimated from the last call's `Usage` (the prompt tokens that will be read uncached). **It proceeds** unless the
   deployment sets `MODEL_SWITCH_CONFIRM=on` (*proposed*), then the run asks first. The switch is a journal record.

   ```mermaid
   sequenceDiagram
     participant P as Person
     participant R as Run
     participant G1 as Gateway A (responses)
     participant G2 as Gateway B (chat)
     P->>R: message picks model B
     R->>R: compare the last call's binding with B's
     R-->>P: status: cache lost, reasoning dropped, about N tokens re-read
     R->>R: journal the switch
     R->>G2: request rendered from the journal for the chat wire
     G2-->>R: answer, usage (cached = 0)
   ```

6. **Migration.** The default flips to `responses` in one release marked breaking; a deployment that talks Chat
   Completions sets `MODEL_WIRE=chat` first. The chart renders `MODEL_WIRE` **only when `modelWire` is set**, so its
   output for every existing value, and the goldens another repository renders from this chart, do not change; that
   repository sets the wire it wants. Request signing ([ADR 0086](0086-a-run-signs-its-model-requests-with-a-certificate.md))
   signs the request target and the exact body whatever they are, so `/v1/responses` and `/v1/messages` are signed as
   `/v1/chat/completions` is, and `run-signer` forwards any path unchanged: a test per wire proves it. Anthropic needs
   its own credential header (`x-api-key`) and `anthropic-version`, which the credentials layer must be able to name.

## Slices

| Slice | What | Proof |
|---|---|---|
| W0 | `adam-model-http` and `adam-model-testkit`; `adam-model-openai` passes the suite unchanged | all its tests pass untouched; the suite is green on `chat` |
| W1 | `ProviderTurn` gains wire and `items`; the types round-trip | a property test of encode, decode, render; a journal written before W1 decodes and renders the same bytes |
| W2 | the Responses wire: request, SSE, errors, usage, `store: false` and encrypted reasoning | the suite on wiremock; a reasoning item survives a tool round trip; a live test behind the existing live variables |
| W3 | the tool-list rules on Responses; `Message::ToolsAdded`; the tier through `allowed_tools` | `tests/prefix.rs` runs over the three wires; a tier change moves no byte of `tools`; `prompt_cache_diagnostics` never says `tools_changed` |
| W4 | the switch: detection, the warning, the record, the confirm setting | a test per kind of switch; the warning precedes the call; the record is in the journal |
| W5 | the Anthropic wire (its path is a setting: Envoy AI Gateway serves Messages at `/anthropic/v1/messages`, a configurable prefix, not `/v1/messages`; *2026-11-29*, owner) | the suite; a thinking block with its signature survives a tool round trip; a deferred tool keeps the cache |
| W6 | the default flips; `MODEL_WIRE`, chart value, docs, `adam-upgrade` | chart render and goldens unchanged; compose mocks for `/v1/responses` and `/v1/messages`; the e2e passes on `responses` |
| W7 | the bench measures cache hit rate and cost per wire | a table in the bench report; the opt-in text-delta path is decided from it |

## Consequences

* A deployment that sets nothing speaks Responses after W6: the release says so, and `chat` is one variable.
* Rule 2 gets a fourth trait with a testkit; the wires cannot drift apart on the behaviour the loop depends on.
* The history grows by the encrypted reasoning items (kilobytes a turn); they are opaque, never logged, never shown (rule 4).
* A tool's refusal at call time (Anthropic, Chat) costs the model a turn it would not have had if the tool were hidden; that is the price of a stable prefix.
* `Message::ToolsAdded` is a breaking change to the closed enum, so a binary older than W3 cannot read a journal written after it: the usual skew rule applies (drain, then upgrade).
* A model switch becomes visible and measurable instead of an invisible bill.

## Alternatives rejected

* **Stay on Chat Completions.** It cannot do tool calls with reasoning on the newest OpenAI models, and it is the worst wire for the cache.
* **`previous_response_id` by default.** It puts the run's state at the provider: no resume on another gateway, no replay from the journal, no zero data retention, and a different gateway cannot continue the chain.
* **One generic wire with provider quirks.** That is today's `adam-model-openai` and it already carries four gateways' extensions; a fourth shape would make the quirks collide.
* **One crate with three modules.** Simpler to publish, but a Responses change would rebuild and retest the other two, and a host could not leave the others out.
* **Refuse a switch.** The person may have a good reason; informing is enough, and `MODEL_SWITCH_CONFIRM` is there for the deployment that disagrees.

## Amended 2026-11-29: Responses is the de-facto wire in our system

The owner's rule: *"Responses API must be the de-facto in our system, before other users, external, goes for Chat API.
Even examples should avoid Chat API."* So everything of ours speaks Responses: the dev mocks (`dev/wiremock/mock-openai`),
the tests of the binaries, the examples, the smoke tests and the compose stack all use `POST /responses`, and nothing in
compose sets `MODEL_WIRE=chat` any more. `chat` stays built, as an opt-in for a gateway that serves Chat Completions
only; its own tests stay in `adam-model-openai`. W6's row is now fully met for the mocks. W7 (the bench measuring
the wires) is not built: the bench still pins `MODEL_WIRE=chat` because its meter forwards Chat Completions only.

## Amended 2026-11-29: the owner's answers

* **A switch asks first.** Asked what adam does by default when a person switches model or gateway mid-run, the owner
  answered *"Require confirmation"*. Decision 5 changes: the warning is the same, but the run **waits for the person's
  confirmation** before the first call on the new binding; a refusal keeps the run on its binding. `MODEL_SWITCH_CONFIRM`
  (*proposed*) now defaults to `on`, and a deployment may set `off` to warn and proceed. A switch the person did not
  choose (the locked-model fallback) still proceeds with the warning, since nobody is there to ask. The alternative
  rejected *"Refuse a switch"* stands; W4 builds the confirmation.
  *Built in W4 (2026-11-29):* `MODEL_SWITCH_CONFIRM` is `on` (default) or `off`; a refusal keeps the old model, and a run
  whose old gateway or wire is gone ends instead.
* **A group's or a mode's words move into the history.** Loading a group or changing the mode still appended its words
  to the system prompt, which on Responses costs the cache of the whole input (W3's finding). The owner chose to *"Move
  into history"*: those words become an in-history record at the point of the load or the change, like the tools
  added (W3's `Message::ToolsAdded`), and the system prompt of a run never changes after its first call. A compaction
  folds them back into the prompt. This is a slice of its own, W3b, after W3.
* **Anthropic restricts by refusal.** For the Anthropic wire (W5) the owner chose *"auto + refusal"*: the tier and modes
  never change `tool_choice` there (it stays `auto`), because a changed `tool_choice` invalidates Anthropic's messages
  cache; the call-time refusal enforces the restriction.
