# adam-engine

adam-rs embedded in an application ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)):
the runtime on the host's tokio runtime, with a store and a model client the host gives, and no server, no protocol and
nothing on the network of its own.

## Approvals

[ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md) slice 5, over [ADR
0050](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0050-hooks-around-the-agent-loop-compiled-first-and-programs-second.md) slice H8: a hook of
the host's asks the person before a tool call runs, and the host answers with a yes or a no.

```rust
struct AsksBeforeWriting;
impl Plugin for AsksBeforeWriting {                                      // adam_engine::adam_llm_agent::Plugin
    fn name(&self) -> &str { "asks" }
    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        // `Decision as PluginDecision`: this crate's own `Decision` is the person's approval.
        Ok(if call.tool == "write_file" { PluginDecision::Ask("Write this file?".into()) } else { PluginDecision::Continue })
    }
}
let engine = Engine::builder(store, agent, model, "m").plugin(AsksBeforeWriting).start().await?;
// ... a run's stream says `EngineEvent::ApprovalAsked(request)`, or `get` says `RunState::AwaitingApproval`:
engine.approve(run, &request.call_id, Decision::Approve).await?;          // or Decision::refuse_because("not now")
```

* **The state.** A run whose question is a hook's approval is `RunState::AwaitingApproval`, not `Waiting`: a typed
  answer runs the call only when it is a clear yes, so a host shows a yes and a no rather than a text box.
  `RunInfo::approval` is the `ApprovalRequest`: the `call_id` that `approve` names (and the call's step id,
  `tool:<call id>`), the `tool`, the hook's own `question`, and the `arguments` the call runs with once approved.
  `RunInfo::question` is the question as a person reads it in text. The engine reads it from the run's head
  (`Conversation::approval`, and the question it parks on, for the same call) on every `get`, `list`, `send` and the
  others, one more read of the store for a run that waits.
* **Nothing more than the step shows.** `arguments` is what the call's step input carries (`StepIo::shown_input`:
  scrubbed by the redactor of `EngineBuilder::step_io`, then cut to 4 KiB; `None` when the steps carry no input), and
  `question` (both of them) went through the same redactor. Without a redactor the arguments are shown as the model
  gave them, as the steps are: a host whose tools see secrets gives one.
* **The events.** `EngineEvent::ApprovalAsked(ApprovalRequest)` when the store shows the run waiting for it, once per
  approval in a stream (a stream opened on a waiting run starts with it); `EngineEvent::ApprovalAnswered { call_id,
  approved }` once the store has the answer: `true` when the call's step `tool:<call id>:approved` is journaled,
  `false` when the call has its answer in the history without that step (a no). The stream reads the store on a
  status, on the agent's `input_required` with `"approval": true` and on the end of the asked call's step; a no is
  not journaled, so its `ApprovalAnswered` may come after the model's next words. A reader that reads only after the
  answer hears `ApprovalAnswered` alone: an approval that no longer waits is not offered. A cancel says no answer.
* **The answer.** `approve(run, call_id, Decision)` checks that the run awaits that call's approval (else
  `NotAwaitingApproval`, `Rejected`, with the call it does await; `Finished` for an ended run; `NotFound`), then sends
  the plain follow-up `answer` sends, `yes` or the refusal's words, under the id `approval:<run>:<call id>:<version>`.
  `answer(run, say)`, `steer` and `send` to the conversation reach an approval too, as text. Every hook is asked only
  in the step that asked: neither the person's yes, nor a replay, nor a restart asks again (H8's journal).
* **Who is asked.** The hooks of `EngineBuilder::plugin`/`hooks` run in every agent; a child run that may not ask the
  person, and a schedule's firing, read `Ask` as `Deny` (H8), so only the conversation's own runs, and a kept-open
  child session's rounds, wait for an approval.
* **Not an A2A extension yet.** The engine is the host's; announcing approvals to A2A clients is a new extension (ADR
  0047's confirmed decision 4), not built.

## Questions (`questions/v1`), typed

When the `questions` tool (or a consent) parks a run on a set of questions, the host reads the set as a value and answers
with a value: no A2A part in its code. The contract is
[`questions/v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1/2-answers-and-helpers.md), section 11.

```rust
use adam_engine::adam_questions::{Answer, Answers};
// `get` says `RunState::Waiting` and `info.questions` holds the set, or the stream says `EngineEvent::QuestionsAsked(set)`:
let set = info.questions.expect("a set");
let answers = Answers { ask_id: set.ask_id.clone(), answers: vec![Answer { id: "db".into(), choices: Some(vec!["pg".into()]), ..Answer::default() }], ..Answers::default() };
engine.answer_questions(run, &set.ask_id, answers).await?;       // or `skipped: Some(true)` for Not now
```

* **The set.** `RunInfo::questions` is the `QuestionSet` while the run is `Waiting` on one, else `None`; `question`
  holds the same set as text. `EngineEvent::QuestionsAsked(QuestionSet)` is said once per set (by `ask_id`) in a
  stream, read from the store, after the `Snapshot`; a stream opened on a waiting run starts with it. `RunInfo`,
  `Turn` and `Firing` are no longer `Eq`: a set is not.
* **The answer.** `answer_questions(run, ask_id, Answers)` checks the answer with the function the `questions` tool
  calls (`adam_ui::read_answers`, over `validate_answers_with`), and only then sends it as the data part the A2A answer
  is, under the id `questions:<run>:<ask id>:<version>`: the run reads it once, in the same journaled step. Not now
  (`skipped: Some(true)`) resumes it too. `answer(run, Say)` with that data part is read the same way (`vymalo_inbound`).
* **A refusal has a code.** `EngineError::Questions(AnswerError)`; `answer_code()` is the closed `AnswerCode`. The
  class is the code's: `Invalid`, or `Rejected` for `not_pending` (the run waits on no set, or on another). Nothing is
  delivered and the run keeps waiting. A run that works is `NotWaiting`, one that ended `Finished`.
* **Files.** For a `file` question, `answer_questions_with_files` takes the `SayPart::File`s the answer names, so
  `file_not_in_thread` and `wrong_type` are checked as on the A2A path.

## Parts: data and files

A message may carry data and file ids beside its text (ADR 0112). A message of parts only is valid.

```rust
let say = Say::new("").with_parts(vec![
    SayPart::Data { media_type: "application/json".into(), value: json!({"page": "Pricing"}) },
    SayPart::File { file_id: id, media_type: "application/pdf".into(), name: Some("plan.pdf".into()), size: 1_048_576 },
]);
engine.send(None, say).await?;
```

* **`SayPart::Data`** reaches the agent as one marked line, `[data <media type>: <JSON>]`, at most 4 KiB of JSON: data, never
  the person's words.
* **`SayPart::File`** names a file the person uploaded by id. The engine builds the same A2A message a server receives, one
  data part of `application/vnd.vymalo.file-ref+json` (`fileId`, `mediaType`, `size`, `filename`), so one inbound conversion
  serves both. The engine never reads the file. Until the agent reads file references, the line is `[attached: ...]`.
* **`Say::check`** refuses a message with no text and no parts, a data part with no media type, and a file with no id or no
  type (`EngineError::Invalid`). `Debug` of a part shows its kind and size, never the data, an id or a name.

## Access tier

`access-tier/v1` ([ADR 0036](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0036-the-coder-keeps-to-the-access-tier-the-person-picks.md)),
for a host that has a person pick how much the agent may do:

```rust
engine.send(None, Say::new("fix the typo").with_tier(AccessTier::Edits)).await?;   // `adam_engine::adam_a2a::AccessTier`
let engine = Engine::builder(store, agent, model, "m").max_access_tier(AccessTier::Edits).start().await?;
```

* **`Say::with_tier`** is the tier of that message's run: `plan`, `edits`, `auto` or `bypass`. It holds until a later message
  names another, and the conversation's next run starts on `auto` again. The engine never raises it on its own.
* **`EngineBuilder::max_access_tier`** is the highest tier a message can work under (default `auto`, as `MAX_ACCESS_TIER` of
  the served agents): a higher one works under it.
* **The agent keeps to it**, in code: every agent of the engine, subagents included, carries an
  [`AccessTierSource`](../adam-assembly/README.md), and a call to a tool above the tier is refused with the reason as its
  result and never runs. A host's own tools count by name: `read_file`, `list_files`, `questions`... need `plan`;
  `write_file`, `edit_file`, `apply_patch` need `edits`; a tool of an MCP server (`<server>__<tool>`) is `plan` when its
  name starts with `get_`, `list_`, `search_`, `read_`..., and anything else needs `auto`: an unknown tool is never offered
  to a person who asked only for a plan. The tier limits what the model does through its tools; it does not confine a
  command a tool runs.
* **Proof:** `tests/access_tier.rs` (a `plan` message refuses the tools above it, `edits` keeps the edit tool, the cap
  holds).

## Reasoning level

`Say::with_reasoning_effort` (ADR 0063): a level the run's model does not list is `Invalid`.
[Embedding](../../docs/how-to/embed-in-an-app.md) says which model, and how a picked model clears it.

## `uploads/v1`

The engine has no HTTP surface, so it lists no agent card and applies no `uploads/v1` itself: the extension (a presigned `PUT` the
orchestrator's thread tools give for a file too large for a message) belongs to a process that serves A2A. A host that embeds the
engine and serves A2A itself lists [`ExtensionConfig::uploads`](../adam-a2a/src/extensions.rs) (`adam-a2a`) on its card, reads the
folder's `limits.max_inline_upload_bytes` from the definition (`AgentDef::manifest().frontmatter.limits`), and makes the request to the
bucket itself; the engine neither signs nor sends one. `adam-agent` and `adam-coder` do this through `adam-service`
(`UPLOADS_INLINE_MAX_BYTES`, the folder's limit wins).

## The example

`examples/chat` is a terminal chat, the smallest application that embeds the engine (the guide:
[Embed adam in an application](../../docs/how-to/embed-in-an-app.md)):

```sh
MODEL_BASE_URL=https://gateway.example.com/v1 MODEL_API_KEY=... MODEL=my-model cargo run -p adam-engine --example chat
```

* `main.rs` builds what the host gives: the model with `adam-model-responses` from `MODEL_BASE_URL`, `MODEL_API_KEY` (unset
  or empty sends no header; not UTF-8 is an error that names the variable) and `MODEL`, the names `adam-service` uses; a
  `MemoryStore`; and the agent, `examples/chat/agent/`, read at startup with `AgentFolder::load` from
  `CARGO_MANIFEST_DIR`, the build machine's path: the development path. An application ships its agent with
  `include_agent!` instead (a comment shows how).
* `app.rs` is the loop, `run(engine, input, out)`: a plain line is a `send` to the conversation; `/steer <text>`,
  `/answer <text>`, `/approve`, `/deny [reason]`, `/cancel`, `/list` and `/quit` (which says `[stopping: the current step finishes first]` while a
  step is in flight). At the end of the input it follows the run to its end or its question, then shuts the engine
  down, so `printf 'hi\n' | ...` prints the answer. A send that starts a new run first reads the last one's end. It prints
  the followed run's text as it streams (a piece by its `offset`, so a repeat is not printed twice), its question when
  it waits (read with `get` on a `Status`), `[behind: N events skipped]`, and how it ended; a refusal is printed with
  its class. It also holds the host's own tool and hook: `save_note` keeps a line in the host's notes, and
  `AsksBeforeSaving` asks before every call of it; `main.rs` installs both (`EngineBuilder::tools`, `plugin`), and the
  chat prints an approval as `? Save the note "..."? (save_note)` to answer with `/approve` or `/deny [reason]`, then
  `[approved]` or `[refused]`.
* `adam-model-responses`, `secrecy` and tokio's `io-std` and `io-util` are **dev-dependencies**: the embedded check reads
  normal dependencies only, so the engine's tree still holds no HTTP client and no TLS stack.
* `--dir <path>` adds the local agent (ADR 0047 slice 7 part 2): the file and command tools over `path`, with the host's
  `/approve` and `/deny [reason]` answering the asks for writes and commands. Without it, the chat is the screen's
  tools only.

## The crates it is built from

The crate's dependencies are the crates an embedded agent needs, each with its server parts turned off, and it
re-exports them:

| Crate | Built without |
|---|---|
| [`adam-a2a-runtime`](../adam-a2a-runtime/README.md), [`adam-a2a`](../adam-a2a/README.md) | `push`, and `server`: the backend port and the A2A types are data here |
| [`adam-ui`](../adam-ui/README.md) | `thread-tools`: `Ui::embedded` and `Ui::screen` |
| [`adam-assembly`](../adam-assembly/README.md) | `remote` (unless the engine's own feature `remote` is on; and `mcp`, unless its feature `mcp` is on): no remote (`a2a:`) subagents, so no A2A client, HTTP client or TLS; `bind` refuses one with `Error::RemoteNotEnabled` ([Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)) |
| [`adam-runtime`](../adam-runtime/README.md), [`adam-llm-agent`](../adam-llm-agent/README.md), [`adam-core`](../adam-core/README.md), [`adam-agent-fs`](../adam-agent-fs/README.md), [`adam-model`](../adam-model/README.md), [`adam-error`](../adam-error/README.md), [`adam-budget`](../adam-budget/README.md), [`adam-device-state`](../adam-device-state/README.md), [`adam-code-tools`](../adam-code-tools/README.md), [`adam-schedule`](../adam-schedule/README.md), [`adam-macros`](../adam-macros/README.md) (`#[tool]`, only the proc-macro crate: `proc-macro2`, `quote`, `syn`) | nothing: they have no server parts |

It also depends on `a2a-lf` (the A2A types, data only: ADR 0047's confirmed decision 1), `tokio` (`rt`, `sync`,
`time`), `futures` (the `Stream` of a run's events), `async-trait` (the engine's event sink), `serde_json` (what a
withheld file says), `thiserror`, `uuid` and `tracing` (a firing whose state cannot be read is left out of
`firings` with a warning, as `list` leaves out a task). `adam-llm-agent` is taken with the feature `schema`
(`schemars` for `#[tool]`'s `JsonSchema` derive), which is otherwise opt-in.

## MCP servers (feature `mcp`)

An agent whose files name MCP servers (`mcp.json`, a local subagent's too) runs only when the host allows them:

```rust
let policy = adam_engine::adam_mcp::McpPolicy::default().allow_stdio(true);   // what MCP_ALLOW_* sets in adam-agent
let engine = Engine::builder(store, agent, model, "m").secrets(secrets).mcp_policy(policy).start().await?;
```

* **Same rules as the servers.** `EngineBuilder::mcp_policy` takes the `adam_mcp::McpPolicy` that `adam-agent` and
  `adam-coder` build from `MCP_ALLOW_STDIO`, `MCP_ALLOW_INSECURE`, `MCP_ALLOW_URL_VARS`, `MCP_MAX_CALL_SECS` and the rest; the
  engine connects with the same `AgentDef::connect_mcp`, so one implementation serves all three. The crate is re-exported as
  `adam_engine::adam_mcp`.
* **Fail closed.** Without `mcp_policy` (or without the feature) `start` refuses such an agent with `EngineError::Invalid`. With it,
  a kind the policy does not allow, an unset `${VAR}` or a server that is down is `EngineError::Agent`, at `start`.
* **Secrets** come from [`EngineBuilder::secrets`], never from files or logs. A server with `when` loads on demand through the
  agent's `load__group__<server>` tool.
* **Tests**: `tests/mcp.rs` (feature `mcp`, over `adam-mcp-testkit`): a call through a server with the host's secret, a kind
  refused, a `when` server loaded on demand.

## Features and environment

Two Cargo features, both off by default, and no environment variables. `mcp` brings the MCP client and its TLS, and the host's `allow_stdio` spawns processes, so
leave it off on a phone (above). `remote` turns on `adam-assembly/remote`: remote
(`a2a:`) subagents run through the A2A client `adam-agent` runs, which brings an HTTP client and TLS, so the embedded tree
check holds without it and fails with it (its self-test plants it). With it, the bearer of `auth: bearer:VAR` is read
from `EngineBuilder::secrets` (never from files or logs; a missing one refuses `start` with `Error::RemoteAuth`), and a
plain `http` remote that is not this machine is refused with `Error::RemoteUrl` unless the host calls
`EngineBuilder::allow_insecure_remotes(true)` (the equivalent of `A2A_ALLOW_INSECURE_REMOTES`). Without the feature `start`
refuses an agent that names a remote subagent. `tests/remote.rs` runs a round against an in-process A2A server and the two
refusals. The example reads `MODEL_BASE_URL`, `MODEL_API_KEY` and `MODEL` (its
`main.rs`, not the engine), and `tests/resume_process.rs` reads `ADAM_ENGINE_TEST_RESUME_CHILD` and `ADAM_ENGINE_TEST_RESUME_FIXED_ID` in the child it starts.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md):

- [The API](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#the-api)
- [A run's events](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#a-runs-events)
- [The phone targets](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#the-phone-targets)
- [The dependency check](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#the-dependency-check)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#tests)
- [See also](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-engine/README.md#see-also)

## Command time of the local agent

`EngineBuilder::local_agent_command_time(default, most)` sets how long a command of the local agent runs when its call asks for no
`timeout` (`default`, 30 s without it) and the most a call may ask for (`most`, the default without it). Both numbers are written
into the descriptions of `run_command` and `run` (`CommandTime`, a `ToolSource` that refines them), so the model does not guess, and
the two tools declare `most` plus half a minute as their time limit (`Tool::time_limit`) so the loop's own 300 s bound does not drop a
command the host allowed. A stop of the run ends the command at once, whatever its time.
