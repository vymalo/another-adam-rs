# adam-model

The model-client seam: the `ModelClient` trait, its request/response types
and a scripted test double.

## Where it sits

The **port** for language models. Agents talk to models only through
`ModelClient`; implementations are separate crates, currently
[`adam-model-openai`](../adam-model-openai/README.md) (any OpenAI-compatible
chat-completions endpoint). [`adam-llm-agent`](../adam-llm-agent/README.md)
consumes the trait. Implementations never retry: `Classify::is_retryable` and
`Classify::retry_after` (both from [`adam-error`](../adam-error/README.md),
re-exported here with `ErrorClass`) tell
[`adam-runtime`](../adam-runtime/README.md) what is worth retrying and how long
the provider asked to wait, and the runtime owns backoff.

## Images

A message names an image by reference and never holds its bytes (ADR 0044).

| Item | What |
|---|---|
| `ContentPart::Image(ImageRef)` | an image in a user or assistant message. `ImageRef { sha256, media_type, bytes, width, height, name?, origin }`; `ContentPart::as_text` of one is `""` |
| `ImageOrigin` | `Person`, `Workspace`, `Mcp`: **closed** on purpose, so a new origin fails to compile wherever a deployment's allowed sources are checked |
| `Message::Tool { images }` | the images a tool returned (default empty, not serialized while empty: a history with no image is the same bytes as before, and an older journal decodes). `Message::images()`, `tool_result_with_images`, `user_with_images` |
| `ModelRequest::urgency` (`Urgency`, default `Interactive`, left out of the JSON then) | how long the call may wait (ADR 0098): a client that serves a lazier level answers it by its mechanism (the Responses client's background mode for `Deferred`), any other refuses it with class `Unsupported`; resolve it with `resolve` first |
| `ModelRequest::image_data` (`ImageData`) | the bytes of the images `messages` name, by SHA-256, **never serialized**: the agent loop fills it inside the step that calls the model. `Debug` says how many, never the bytes. A reference with no entry is sent as `ImageRef::missing_line()` |
| `ModelClient::input_modalities(model) -> InputModalities` | what the deployment declared the model of that alias can read: text only by default, never guessed from a name (`InputModalities::images: Option<ImageLimits { max_bytes, max_count, max_side, sources }>`, `#[non_exhaustive]`). `Arc<T>` forwards it. `MockModel::seeing_images(limits)` |

**Breaking** for code that builds or matches these types: `ContentPart` gains a variant, `Message::Tool` a field and `ModelRequest` fields (`..Default::default()` or `..` fixes a literal or a pattern); `ModelRequest::messages` is an `Arc<Vec<Message>>` where it was a `Vec<Message>` (reads are unchanged through `Deref`, an append is `Arc::make_mut`, and a literal needs `.into()`), which is a breaking change to a public field; `ModelClient` gains a provided method, so no implementer breaks.

## Per-model profiles

`MODEL_ALIASES_FILE` (ADR 0063, ADR 0064) declares, for each model a deployment can call, whether it takes a
reasoning setting, which levels it accepts, how they are sent, its output cap, its context window
([ADR 0088](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0088-the-context-window-follows-the-model-and-the-history-budget-is-200k.md))
and the members merged into its requests only. The types live here; the file is read by the binary (`adam-service`'s `ModelConfig`), and nothing
in this crate touches the file system.

| Item | What |
|---|---|
| `ReasoningEffort` | `None`, `Minimal`, `Low`, `Medium`, `High`, `XHigh`, `Max`, spelled `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`. Closed on purpose, `ALL` lowest first, exhaustive `as_str`/`FromStr`, serde lower case, `Ord` in that order. `none` is a real level (some models reason unless it is sent); **absent** sends nothing |
| `ReasoningWire` | `ReasoningEffort` (`{"reasoning_effort": ...}`, the only one verified on the deployment's gateway), `ReasoningObject` (`{"reasoning": {"effort": ...}}`), `ThinkingBudget` (`{"thinking": {"type": "enabled", "budget_tokens": n}}`); serde snake case |
| `ModelProfile` | serde camelCase, `Default`, unknown members ignored: `reasoning_efforts`, `reasoning_wire`, `reasoning_budgets`, `reasoning_effort`, `max_output_tokens`, `max_output_tokens_limit`, `context_window` (`contextWindow`, the model's window in tokens, 1 to `MAX_CONTEXT_WINDOW`; profile only, no preset sets it), `extra_body`, `preset`, `fallback` (the model a run continues on, once, when this one is locked: another profile of the document), `endpoint` (the deployment's own **endpoint label** for the model: a label only, never a provider, a host, a URL or a key; what a `model-pick/v1` choice carries beside its alias, ANR-623, read by `endpoint_of`). A profile with only a cap or only an extra body is valid. **Breaking:** `ModelProfile::fallback`, `Preset::fallback`, `ModelProfile::endpoint` and `ModelProfile::context_window` are new public fields of structs that are not `#[non_exhaustive]`: a literal needs them (or `..Default::default()`) |
| `Preset`, `ModelProfiles` | a named bundle (`reasoning_effort`, `max_output_tokens`) and the document (`profiles` by model id, `presets` by name). `profile(id)`, `preset(name)`, `preset_of(id)`, `endpoint_of(id)` |
| `ModelProfiles::parse_json(text)` | parse and validate, **JSON only for now** (the workspace has no YAML parser). `Err(Vec<String>)` lists every problem, each naming the profile (or preset) and the key, but not the file: the caller adds the path. A file with any problem is refused whole |
| `MAX_CONTEXT_WINDOW`, `resolve_context_window(profile, configured)` | 2^53 − 1, the largest window (a profile's and `DEFAULT_MODEL_CONTEXT_WINDOW`'s); and **the one rule** of a model's window (ADR 0088): the profile's `contextWindow`, else the window configured for that alias outside the profiles, else `None`. `ModelClient::context_window`'s default, `MockModel` and `OpenAiCompatible` answer through it, so the history budget, the output cap and each `usage/v1` report read the same window for an alias, a subagent's included |
| `DEFAULT_MAX_OUTPUT_TOKENS` | 128,000: the cap a call asks for when its folder, its preset and its model's profile set none (ADR 0064). The assembly resolves it per model and clamps it to the model's limit and window; the loop's `Limits` default is the same value |

The rules, all of them refusals at load: a level outside the vocabulary; an unknown wire; a duplicate level (the
list is sorted lowest first); a budget for an undeclared level, a declared level with no budget, or a budget of
`0`; `none` declared with the `thinking_budget` wire, whose shape has no disabled form (a level that means "do not
reason" would send `thinking: {type: enabled, ...}`: leave `none` out or use another wire); an effort outside the
model's levels (a profile's own, or a preset's); an unknown preset; efforts without a
wire, a wire with no efforts, or budgets without `thinking_budget`; a cap of `0`, or above
`maxOutputTokensLimit` (a preset's too); a `contextWindow` of `0` or above 2^53 − 1; a `fallback` that names itself or a model with no profile; an `extra_body` member the runtime owns (`RESERVED_EXTRA_BODY_KEYS`:
`model`, `messages`, `tools`, `tool_choice`, `stream`, `reasoning_effort`, `max_tokens`,
`max_completion_tokens`). `reasoningEfforts: []` says the model takes no reasoning setting.
`endpoint` is the one member that never refuses the document: a blank, non-string or over-long label
(over `MAX_ENDPOINT_LABEL_LEN`, 128 bytes) is *omitted*, so a card lists no endpoint rather than a
guessed one (ANR-623).

`ModelRequest::reasoning_effort` carries the level a call asks for (ADR 0063); the agent loop sets it
from the run's protected context key `vymalo.reasoningEffort`, else the agent's default. The
OpenAI-compatible client sends it through the model profile's `reasoningWire`, after the extra body,
which it wins over where the two would duplicate a member (`crates/adam-model-openai/README.md`,
*Reasoning effort*); a model with no profile or no wire sends nothing. The profile's `extra_body` is
ADR 0064 slice 3.

## Refusals

[ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)
decision 3. A client that gets an answer of status 400 or above builds a `Refusal` and asks its provider
`parks(&refusal)`. `Park::No` keeps the error the call always had (`StaticBearer`, the device grant and
`RenewingCredentials` answer it, so a wrong key fails as before); any other answer is `Refused { .., park }`.
The slug `model_locked` on a status other than `402` is `ModelLocked` for every provider. A `402` is `Refused`
with the slug `over_limit` whatever the gateway's problem document called it, so the person reads one event: the run
tries another model once and parks until it is woken when none is left (ADR 0067 decision 3, amended
2026-11-25). Nothing parks a run in this crate: the LLM agent's park is its own slice.

`InjectedRun` answers by the slug, whatever the status, and a `402` says the person's usage limit is
reached whatever the slug:

| Answer | Park |
|---|---|
| `unauthenticated`, `run_not_bound`, `lease_expired` | `OnTimer(FIRST_PARK)` |
| any `402` (`over_limit`, `model_locked`, or no problem document) | `UntilWoken` |
| `rate_limited`, `unavailable` | `OnTimer` of `Retry-After`, clamped to `FIRST_PARK ..= MAX_PARK` |
| none (`ProblemType::Absent`), on a `401` or `403` | `OnTimer(FIRST_PARK)`, as `unauthenticated` (*unverified* that an edge's denial has no problem body) |
| `model_locked` on another status, another slug, a `type` that cannot be read (`ProblemType::Unreadable`), none on another status | `No` |

## Features and environment

None.

## See also

[`adam-model-openai`](../adam-model-openai/README.md),
[`adam-model-http`](../adam-model-http/README.md) (what the wires share),
[`adam-model-testkit`](../adam-model-testkit/README.md) (the suite every wire passes),
[`adam-llm-agent`](../adam-llm-agent/README.md),
[`adam-error`](../adam-error/README.md),
[root README](../../README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model/README.md#api-at-a-glance)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model/README.md#errors)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-model/README.md#tests)
