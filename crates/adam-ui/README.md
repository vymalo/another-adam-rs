# adam-ui

The screen's UI catalog as model tools for an adam-rs agent: ask a set of questions the person answers a step at a time, show
cards and diagrams, read which components there are, and call the tools of the conversation. Every adam agent
can use it; the binaries wire it in a few lines.

## Where it sits

The orchestration layer's chat (`vymalo/another-agentic-system`) tells an agent, in the A2A messages it sends,
**which components its screen can draw** (the UI catalog, [`ui-catalog-v2`][uicat]) and gives it **one MCP
endpoint for the conversation** (the thread tools, [`thread-tools-v1`][tt]). Both are optional A2A extensions an
agent announces on its card. This crate sits above [`adam-llm-agent`](../adam-llm-agent/README.md) (tools, the
inbound context, tool sources), [`adam-a2a-runtime`](../adam-a2a-runtime/README.md) (`vymalo_inbound` puts the
extensions of a message in the run's context) and [`adam-mcp`](../adam-mcp/README.md) (`Endpoint`, one request per
connection), and it is used by [`adam-coder`](../../crates/adam-coder/README.md) and
[`adam-agent`](../../bin/adam-agent/README.md). The decision is
[ADR 0006](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0006-a2ui-and-the-vymalo-extensions-in-adam-rs.md).

[uicat]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/ui-catalog-v2.md
[tt]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/thread-tools-v1.md
[mt]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/mentions-v1.md

## API at a glance

| Item | What |
|---|---|
| `Ui::new(McpPolicy)`, `Ui::with_client(..)` | the tools and the source of one agent process, sharing the catalogs it has read. `McpPolicy` is the deployment's (`MCP_ALLOW_INSECURE` decides whether the thread-tools URL may be plain `http` to another machine; the call timeout, and `thread_tools_max_call`, the cap of `THREAD_TOOLS_MAX_CALL_SECS`) |
| `Ui::tools() -> ToolSet` | `questions`, `show`, `ui_catalog`, `plan_work`, `plan_check`, `plan_add`, in that order (**six tools; it was three**: the specs are part of the prompt's stable prefix, so their order is fixed and a build that adds one changes every agent's prefix once). `ask_user` is gone (a hard cutover, no agent keeps it): `questions` takes its place and its position |
| `Ui::embedded()` | the same tools with **no thread-tools client** ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md), every build): a catalog a message carries is used, one that would have to be read again is not (the tool says so and the agent answers in text), and no endpoint is ever asked, even when a message names one; its `source()` offers and calls nothing |
| `Ui::screen() -> ScreenSource` | the screen's source for an agent without thread tools: no tool, the "Mentioned agents" block and `show` described with the components of a catalog this process holds, as `ThreadTools` does them. Register it **or** `source()`, never both |
| `Ui::source() -> ThreadTools` | a `ToolSource` that offers **every tool the thread-tools endpoint lists, under its listed name**, read once per grant (a turn reuses the listing; a new grant, a refused call or `LISTING_TTL` lists again), **except `get_ui_catalog`** (the model has `ui_catalog`; the relayed tools of attached servers and `ask_agent` appear with no change here) and any name under `load__` (the loaders' reserved prefix; left out with a warning), and that **describes `show` with the components of the conversation's screen** (`ToolSource::refine`, from the catalogs this process holds). Add it last among an agent's sources, with `BoundDef::attached_tools` (a lean agent then has the tools of attached servers behind `load__group__mine`, ADR 0066 S2) or `tool_source` (every tool in every request), and register `Ui::tools()` on the same agent. Its listing marks as **eager** (`Listing::eager`) the contract's tools it lists (`turn_output`, `ask_agent`, `request_upload`, `get_ui_catalog`) and every tool whose `_meta["thread-tools/v1"].loading` is exactly `"eager"` (`LOADING_EAGER`; the orchestrator says it for a server the deployment attaches to the agent's new threads by default), so a lean agent always has them. Any other value, or none, leaves the tool behind the loader. It declares **the whole set** (`ToolSource::declared`, ADR 0054 decision 4, amended 2026-11-28): the contract's tools it knows by name and does not hide (`GET_UI_CATALOG`, `TURN_OUTPUT`, `ASK_AGENT`, `REQUEST_UPLOAD`) and the shape `RELAYED_SHAPE` (`*__*`) of the `<server>__<tool>` tools it relays from the servers a person attached. A session's set is therefore complete, and `tools: ["github__*"]` or `["github__search"]` is admitted; a source with no client (`Ui::embedded()`) declares nothing, which is complete too |
| `Questions`, `QUESTIONS`, `ask_id(call_id)`, `answer_summary(set, payload)`, `read_answers(set, payload)` (the one reader of an answer: `Ok(None)` for words, `Ok(Some(Answers))` for a good one, the `AnswerError` of the rule it breaks otherwise; `adam-engine`'s `answer_questions` calls it before it delivers a typed answer), `entries_any`, `entries_of`, `only_choice`, `SummaryEntry` | `questions { title?, intro?, questions[] }` (`questions/v1`, built on [`adam-questions`](../adam-questions/README.md)): the tool adds `v` and `askId` (`ask-` and the call's id as an identifier, at most 64 characters), makes the ids left out (`q1`, `o1`), maps an option's `attachments: [{sha256, caption?}]` to file references (only files this process uploaded by reference have an id: any other is refused to the model), drops an `explore` (no `child-sessions/v1` helper is offered), writes a bound in the type its kind takes when the model wrote it in the other one the parameters allow (`"max": "2"` of a `multiple` question is `2`, `"min": 0` of a `number` question is `"0"`), checks the set with `QuestionSet::validate` and **refuses an invalid one to the model with its code**, then parks the run (`ToolError::NeedsInput`): the status is the questions as numbered lines and a data part of `application/vnd.vymalo.questions+json`. `Tool::read_answer` reads the answer (`application/vnd.vymalo.questions-answer+json`, as the payload's `questionsAnswer`) with `validate_answers_with`: a broken one is asked again with its code, a good one is the tool result as a short summary (`The person answered your questions (ask-<id>):`, an entry per question with `chose <option id> "<label>"`, `other`, `value`, `note`, `file`, `skipped`), and "Not now" ends the call with one sentence. Words typed instead reach the model as they are. `answer_summary` is that check for a reader that must judge an answer before the run does (the coder's consent); `entries_any`, `entries_of` and `only_choice` read a summary back |
| `Show`, `SHOW`, `MAX_BLOCKS` | `show { blocks, title? }`, at most 16 blocks; refuses a `Choices` block |
| `UiCatalogTool`, `UI_CATALOG` | `ui_catalog {}` |
| `PlanWork`, `PlanCheck`, `PlanAdd`, `PLAN_WORK`, `PLAN_CHECK`, `PLAN_ADD` | the plan tools: see *The plan* |
| `Ui::upload_access(&context)`, `Ui::upload(&access, &request, bytes)`, `UploadAccess`, `UploadRequest`, `Uploaded`, `UploadError` (feature `thread-tools`) | `uploads/v1`, the agent's side: `upload_access` says whether the run may upload (the latest message activated the extension, `vymalo.uploads`, and the run holds a usable thread-tools grant) and the most one file may be, or a sentence for the model; `upload` asks the grant's endpoint for a slot and `PUT`s the bytes (`adam_mcp::Uploader`). The grant's token and the slot's URL are in no `Debug` and no error. Tests: `tests/uploads.rs` |
| `Ui::uploads(threshold) -> UiUploads`, `UiUploads` (a `adam_mcp::FileUploads`), `Ui::share_text(uploads) -> ShareText`, `ShareText`, `SHARE_TEXT` (feature `thread-tools`) | `uploads/v1` for every tool that holds a file, **one implementation**: `UiUploads` sends a file by reference over the run's thread-tools grant (the coder's `share_file`, a folder agent's `share_text` and a `files: true` MCP result all use it; hand it to `McpPolicy::file_uploads`). `share_text { name, content \| output_id, media_type? }` gives the person a **text file** (`text/plain`, `text/markdown`, `text/csv`, `application/json`): inline within the threshold, by reference over it, refused (never inline) when no message activated the extension or the run has no grant; secrets the process hides are scrubbed before the hash. It is **not** in `Ui::tools()` (the lean default stays six tools): register it on an agent that should have it; `adam-agent` does when a folder's `tools:` names `share_text`. Tests: `tests/share_text.rs` |
| `ThreadTools`, `ThreadToolsClient`, `META_KEY`, `GET_UI_CATALOG`, `TURN_OUTPUT`, `TURN_OUTPUT_DELIVERED`, `ASK_AGENT`, `REQUEST_UPLOAD`, `RELAYED_SHAPE`, `LOADING_EAGER` | the source (`ThreadTools::new` lists everything the endpoint lists; `hiding(name)` leaves one out), and the client behind it and behind the refetch (`with_clock` for tests of the expiry). `RELAYED_SHAPE` is the `*__*` shape its declaration names for a relayed `<server>__<tool>` |
| `Catalog`, `Claimed`, `Component`, `CatalogError`, `canonical_json`, `catalog_digest` | a catalog read and checked against the digest it claims; `validate(instance)` against a component's schema; the canonical form and the digest of [the contract](https://github.com/vymalo/another-agentic-system/blob/66db4ee5c885c12f28367a4c623f9c97c38e0930/docs/api/ui-catalog-v2.md#2-digest-version-and-the-lock) |
| `CatalogCache`, `MAX_CACHED_CATALOGS` | the catalogs this process holds, by digest (8, the oldest dropped) |
| `card_extensions()`, `with_card_extensions(card)` | the card entries: A2UI v1.0 (`acceptsInlineCatalogs: true`), `ui-catalog/v2`, `thread-tools/v1`, `mentions/v1`, `questions/v1`, `steer/v1` (the host's promise that a message sent to a running task is read and never lost; `adam-llm-agent` keeps it) |
| `A2UI_VERSION` | `1.0`: the A2UI version the surfaces are written for (every operation says it in `version`) and the `protocolVersion` a catalog must have |
| `comparable(text)`, `is_format_or_control(c)` (re-exported from `adam-a2a-runtime`, which marks typed lines with them) | `text` as it is compared: without whitespace and without control or format characters (U+FEFF, the zero-width and bidirectional marks), in lowercase; the characters are those of Unicode categories Cc and Cf (*verified 2026-10-11*, Python 3's `unicodedata`, Unicode 14.0, widened for later versions) |

## Wiring

```rust
let ui = adam_ui::Ui::new(mcp_policy);                          // once, at startup
let tools = my_tools.extend(ui.tools());                        // questions, show, ui_catalog, plan_*
let bound = def.bind(tools)?.attached_tools(ui.source());       // BoundDef::attached_tools of adam-assembly
let card = adam_ui::with_card_extensions(def.card(url, ver)?);  // announce the extensions
let agents = Agents::new(name, register).inbound(vymalo_inbound); // adam-service: read the screen's messages
```

The three pieces are independent and each degrades on its own: an agent that lists no extension on its card gets
messages without the metadata, so `show` and `ui_catalog` find no catalog and answer in text (`questions` needs none); an agent that does not set the
inbound function reads a screen's action as JSON text.

`Ui::screen().requiring_an_offer()` also **leaves `show` and `ui_catalog` out of the run's tools** (`ToolSource::withhold`, `Withheld::unlisted`)
when the message's renderer offered no catalog this turn, or none the thread names (`adam-engine` uses it; the default source and `ThreadTools` keep both): a tool the model is offered must work, and these
two can only say "answer in text" there. An embedded host that draws no surface (the desktop app's agent) is such a screen. An offer of
the current catalog keeps them.

## Features

| Feature | Default | Effect |
|---|---|---|
| `thread-tools` | **yes** | `thread-tools/v1`: `Ui::new`, `Ui::with_client`, `Ui::source`, `ThreadTools`, `ThreadToolsClient`, `Clock`, `GET_UI_CATALOG`, `LISTING_TTL`, `META_KEY`, `TURN_OUTPUT`, `TURN_OUTPUT_DELIVERED`, `ASK_AGENT`, `REQUEST_UPLOAD`, `RELAYED_SHAPE`, `LOADING_EAGER`, and the reading of a catalog again, over `adam-mcp` (`rmcp`). The tests that use them say `required-features = ["thread-tools"]`, so `cargo test --no-default-features` runs the rest (`tests/embedded.rs` and the unit tests). Without it ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md), the embedded set) the crate is the screen's tools over the catalog a message carries, `Ui::embedded` and `Ui::screen`; `adam-a2a` and `adam-a2a-runtime` are dependencies with `default-features = false` |

## See also

[`adam-llm-agent`](../adam-llm-agent/README.md), [`adam-a2a`](../adam-a2a/README.md),
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md), [`adam-mcp`](../adam-mcp/README.md),
[`adam-coder`](../../crates/adam-coder/README.md), [`adam-agent`](../../bin/adam-agent/README.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-ui/README.md):

- [The tools](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-ui/README.md#the-tools)
- [The plan](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-ui/README.md#the-plan)
- [How a catalog reaches a tool](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-ui/README.md#how-a-catalog-reaches-a-tool)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-ui/README.md#tests)
