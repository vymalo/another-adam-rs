# adam-engine

adam-rs embedded in an application ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)):
the runtime on the host's tokio runtime, with a store and a model client the host gives, and no server, no protocol and
nothing on the network of its own.

## The API

```rust
let engine = Engine::builder(store, agent, model, "my-alias")   // DynStore, AgentDef, DynModel, alias
    .secrets(my_secrets)                                         // optional: default_secrets()
    .limits(limits)                                              // optional: Limits::default()
    .models(profiles)                                            // optional: ModelProfiles::default()
    .reasoning_effort(ReasoningEffort::High)                     // optional: the root's level, over preset/profile
    .plugin(AsksBeforeWriting)                                   // optional: the host's hooks (an `Ask` parks for approval)
    .step_io(StepIo::default().redact(scrub))                    // optional: what a step (and an approval) shows of a call
    .start()
    .await?;
let turn = engine.send(None, Say::new("hello")).await?;          // a new conversation
engine.send(Some(&turn.conversation), Say::new("and?")).await?;  // the next message of it
engine.shutdown().await?;
```

| Call | What it does | Refused with (class) |
|---|---|---|
| `Engine::builder(store, agent, model, alias)`, then `start()` | migrates the store, releases the leases a fixed `Limits::worker_id` holds (`Store::release_worker_leases`: the runs its last process was stepping are claimed at once; nothing with the default, `None`), resolves the turn keys (`EngineBuilder::turn_keys`, ADR 0068 decision 9: a store that outlives the process needs the host's, and one that dies with it gets `<dyn TurnKeys>::ephemeral()`; `Engine::turn_keys` answers them), binds the agent with the screen's tools of an embedded agent (`adam_ui::Ui::embedded`: `ask_user`, `show`, `ui_catalog`, `plan_*`, and `Ui::screen` as its source) and the host's own (`EngineBuilder::tools`, a `ToolSet`: an `FnTool`, or `#[tool]` functions from `adam = { default-features = false, features = ["macros"] }`, which keeps the embedded set; together they are the catalog the files' `tools:` selects from), the process's pools when the host built some (`EngineBuilder::admission(DynAdmission)`, ADR 0065: every model call and every tool call of every run asks it for a seat; without one nothing is admitted), gives it the model, the deployment's profiles (`EngineBuilder::models`) and the host's level for the root (`EngineBuilder::reasoning_effort`, applied when the folder sets none and validated then; the folder's key wins, and the builder's level wins over the agent's `model_preset` and the profile), so the folder's `reasoning_effort`, its `model_preset`, the profile and the profile's base preset resolve each agent's effort and output cap per model (ADR 0063 decision 8, ADR 0064), registers its scheduler and makes the store's scheduler runs match the folder's `schedules/` (see *Schedules*), gives the backend the folder's `commands/` (a message `/name args` is expanded from `commands/<name>.md` before it is stored, as on the server surfaces), and spawns the worker on the current tokio runtime | `NoRuntime` (`Invalid`) outside a tokio runtime; `Invalid` for a zero `lease_ttl` or a `worker_id` of `Some("")`; `NoTurnKeys` (`Invalid`) for a store that outlives the process without a turn key (ADR 0068 decision 9); `WorkerIdInUse` (`Rejected`) for a fixed id another live engine of this process uses on the same store; `Store` (the store's: its migration or the release); `Invalid` for an `mcp.json` or an `a2a:` subagent, the subagents' included: the engine runs neither yet, and refuses them itself, so what it accepts does not depend on the features another crate of the build turns on in `adam-assembly`; `Agent` (the definition's, `Invalid`): an empty alias, a tool nobody registered or one registered twice, a secret refused, an effort the model's profile does not take (the folder's, the builder's or a preset's), a `model_preset` the profiles do not declare, a preset above the model's `maxOutputTokensLimit`; `Schedules` (the reconcile's class) when the scheduler runs cannot be made to match the folder |
| `send(None, say)` | starts a run in a new conversation (`Delivered::Started`) | `Invalid` for no text or no id; `Stopped` (`Rejected`) after `shutdown` |
| `send(Some(&conversation), say)` | the latest run of the conversation has ended: a new run that continues it, the agent starting from its state, the transcript included (`Continued`); it is still open: the message is delivered to it, as a steer while it works (`Steered`) or as the answer while it waits (`Answered`), by the state read just before. A `Say` that already started a run starts nothing (`Repeated`) | `NotFound` for a conversation the engine has no run in; `Refused` (`Rejected`) for a child session that refuses it (closed, at its rounds, or its rounds already working) |
| `steer(run, say)` | a message for a run that works: it reads it at its next step, and a run about to finish takes another step first; a waiting run takes it as its answer | `Finished` (`Rejected`) for a run that ended; `NotFound`; `Unavailable` (`Transient`) when its state moved under the call |
| `answer(run, say)` | the answer to the question a waiting run asked; it works again. A run that awaits an approval takes the text as its answer too, read by `adam_llm_agent::approves`: only a clear yes (`yes`, `ok`, ...) runs the call | `NotWaiting` (`Rejected`) for a run that works; `Finished` for one that ended; `NotFound`. A refusal names the state read after it, never one it did not read |
| `approve(run, call_id, Decision)` | answers the approval the run waits for (`RunState::AwaitingApproval`, the call `RunInfo::approval` names): `Decision::Approve` runs that call once, with the arguments the request showed, in the journaled step `tool:<call id>:approved`; `Decision::Refuse(reason)` answers the call with the reason (`no` without one; a reason that reads as a yes, `ok`, is sent as `no: ok`) and the run goes on. Two clicks on one approval are read once (the message id is the run's, the call's and the parked version's). See [Approvals](#approvals) | `NotAwaitingApproval` (`Rejected`) for a run that works, waits on a plain question, or awaits another call's approval (named in `awaited`): nothing is delivered; `Finished`; `NotFound` (a firing too: nobody approves one); `Stopped` |
| `cancel(run)` | ends the run `Cancelled`, a schedule's firing included; a cancelled run is answered as it is | `Finished` for a run that ended otherwise; `NotFound` |
| `list(ListQuery)` | a `Page<RunInfo>` of the engine's runs, the most recently updated first, by cursor (`page_size`, at most 100, default 50; `conversation`; `after(token)`) | `Invalid` for a token of another query |
| `helpers()` | the helpers a person may start a child session with (`SessionHelper`: `name`, `description`): the root's local subagents; empty without one | |
| `start_session(&conversation, StartSession, say)` | starts a session of a helper in the conversation (`StartSession::new(helper, description)`, `.keep_open()`), `say` its first message: a `Turn` whose `run` is the first round, in the session's own `conversation`; the parent takes no turn; the same `say` again is `Repeated`. Talk to it with `send(Some(&session_conversation), ..)` (an idle session's next round is `Delivered::Continued`, a repeat `Repeated`), list its rounds with `list`, read them with `get`, `events`, `files` | `Invalid` for no helper of that name, a blank or long description, no text, no helper at all, or a session's own conversation; `NotFound` for a conversation the engine has no run in; `Refused` (`Rejected`) for a session too many, open or working (`Limits::sessions`) |
| `sessions(&conversation)` | the conversation's sessions (`SessionInfo`: `session`, `conversation`, `helper`, `description`, `keep_open`, `state` `Working`/`Idle`/`Closed`, `round`, `latest`), open first, then the most recently closed | `Invalid` for a session's own conversation; `NotFound` for a conversation this engine has not; `Unavailable` when they cannot be listed (never an empty list then) |
| `close_session(&session_conversation, cancel)` | closes the session: an idle one by a round of its own, a working one when its round ends, or at once with `cancel`; closing a closed one answers its latest round, and a closed session takes no message (`send` is `Refused`) | `Invalid` for a conversation that is not a session's, or an agent with no helper (the close is never sent as a message) |
| `get(run)` | the `RunInfo`, or `None`; a schedule's firing too (see *Schedules*) | |
| `firings(FiringQuery)` | a `Page<Firing>` of the runs the agent's `schedules/` fired, the most recently updated first (`schedule`, `page_size`, `page_token` as for `list`): each its `RunInfo` and its `adam_schedule::Trigger` (`agent`, `name`, `due`) | `Invalid` for a page token of another query |
| `commands()` | the agent's commands (`adam_agent_fs::Command`: `name`, `description`, `argument_hint`, `template`), in name order: what the host lists in its `/` menu, as a client reads them from the card (`commands/v1`) | |
| `files(run)` | the files the agent handed over in the run (`RunFile`: `name`, `mime_type`, `filename`, `len`, `sha256`), in the order they were emitted, without their bytes | `NotFound` for a run this engine has not (as for `get`: a firing is one it has); `Unavailable` (`Transient`) or `Internal` when the store cannot be read |
| `file(run, sha256)` | the bytes (`Arc<[u8]>`) of the run's file with that SHA-256, as `files` or the event's `WithheldFile` says it; `None` for no such file, or bytes gone from the store | as for `files`, and `Store` (the store's class) when the bytes cannot be read |
| `events(run)` | `RunEvents`, a `futures::Stream` of `Result<EngineEvent, EngineError>`: the run's recent events, then the live ones, then `Ended` once the store says the run has ended; a run that has already ended gives `Ended` at once. See [A run's events](#a-runs-events) | `NotFound` for a run the engine does not have, refused at the call (the stream would have nothing to say) |
| `resources()` | `ResourceReport`: what the process's pools hold now, the ceiling of each (`adam_budget::Limit`, `Unlimited` when the deployment set none, never a zero), the token bucket when the budget meters one, and the host's device readings when it pushed a device — the report of ADR 0065 decision 9, which names no person, run or conversation. A stream of a working run also carries it at most every 2 s (`EngineEvent::Resources`); see [A run's events](#a-runs-events) | |
| `set_device_state(device)`, `EngineBuilder::device_state(device)` | the host's `DynDeviceState` (`adam_device_state::DeviceState`): the four readings the report carries. The readings reach the report **and lower the admission** from the next ask on, by `adam_budget::DeviceRules` (battery below 20 % or low-power: one run at a time, never below one; hot device: new model and tool calls held); no new background command and no ask-first for a clone or large fetch on a metered network are **not enforced** (an `Ask` cannot say). Without one, the report carries no readings, which is not a device on mains and cool (ADR 0065 decision 8) | |
| `EngineBuilder::hooks(HookSet)`, `EngineBuilder::plugin(plugin)` | the host's hooks around the agent loop (ADR 0050), as `LlmAgentBuilder::hooks`/`plugin` take them, for **every** agent the engine runs, the root and each subagent, before the plugins its file names (`adam_assembly::BoundDef::hooks`). A `before_tool` hook's `Decision::Ask` (the plugin's `Decision`, `adam_llm_agent::Decision`, not this crate's approval one) parks the run for the person's approval. Default none; `plugin` appends, `hooks` replaces | |
| `EngineBuilder::step_io(StepIo)` | what a tool call's step shows of its input and output, and what is scrubbed first (`adam_llm_agent::StepIo`), for every agent; an approval shows its call through it too, never more than the step does. Default `StepIo::default()`: both shown, cut to the contract's bounds, no redactor | |
| `EngineBuilder::local_agent(dir)` | a local agent over the person's directory `dir` ([ADR 0047] slice 7 part 2): the file and command tools of [`adam-code-tools`](../adam-code-tools/README.md) over an `adam_code_tools::PersonDir` (`read_file`, `read_files`, `write_file`, `edit_file`, `apply_patch`, `run_command`, `run`), with a host-side hook that asks before every write or command (reads are never asked; a missing or empty argument still asks, fail-closed). The directory is opened once at `start` (`PersonDir::new(&path, std::iter::empty::<&str>())`, no `&[]`) and shared with the tools through `State<PersonDir>`; the same `Engine::approve` answers the ask. The directory is **never owned, cleaned or restored**: a write stays, a command's changes stay, and the run's listing tells the model what changed. Additive: the screen's tools of an embedded agent and the host's own (`EngineBuilder::tools`) are still there. Exposed pieces for a host that wants its own composition: [`adam_engine::local_agent::tool_set`] (the `ToolSet`) and [`adam_engine::local_agent::plugin`] (the asking hook, named `asks-before-writing-or-command`). The embedded tree carries `adam-code-tools`, `adam-macros` and `adam-llm-agent`'s `schema` feature; `tools/embedded-deps/check.sh` is the gate (no binary refers to `adam_llm_agent::__private::schemars`) | `Invalid` for an unreadable directory (a missing path, a file or a symlink: the only error path at `start`) |
| `EngineBuilder::device_rules(rules)`, `set_device_rules(rules)` | the person's switches, `adam_budget::DeviceRules`, every rule on by default; they act on the admission only | |
| `admission()` | the admission as the engine asks it, device rules included, so a host's own run takes a seat the rules count; `None` without one | |
| `shutdown()` | waits for the messages being written, then nothing new is claimed and the steps in flight finish and commit; it returns once the worker has stopped, and so does every concurrent or later call; every clone stops; reads and `cancel` still work. Dropping a `shutdown` before it is done (a timeout around it) aborts the worker, and so does dropping the last engine, as a killed process would: the next engine started with the same fixed worker id claims its runs at once, any other once their leases run out | what the worker ended with |

The types are the engine's own: `Say { id, text, model, prompt_statement, tier }` (**a new public field**; `Say` is
`#[non_exhaustive]`, built with `Say::new`; `Say::with_prompt_statement(PromptStatement)` gives the run the person's
envelope, on a device `PromptStatement::envelope`, which every model call of that run carries, ADR 0077 amended
2026-11-25; the host signs its calls by wrapping its client's credentials in `adam_model::SignedRequests` with its turn
keys, ADR 0068 amended 2026-11-25; the engine's caller always activates `prompt-statement/v1`; `Say::with_tier(AccessTier)` works that message's run under the tier the person picked (`access-tier/v1`, ADR 0036), the same context entry a served front sends, so the agent withholds every tool above it and caps every one it keeps, and the conversation's next run starts on the agent's own tier again; the id makes a send idempotent: the same `Say` again reaches
the run its first attempt started; `Say::with_model(alias)` asks that the run be answered by `alias` with its profile's cap and
level, refused as `EngineError::Invalid`, nothing written, when the root agent cannot be bound to it (not its own alias, and no profile in `EngineBuilder::models` that resolves for it), and as `EngineError::Refused` once the run has switched to its fallback; ADR 0064 amended 2026-11-23), `Turn { conversation, run, delivered, info }`, `Delivered` (`Started`, `Continued`, `Steered`, `Answered`,
`Repeated`: a closed enum, so a new way of delivering breaks a `match` on purpose; a message to a run that awaits an
approval is `Answered`), `RunInfo { run, conversation, state, question, output, error, approval }` (**`approval` is
new**: `Some(ApprovalRequest)` only while `AwaitingApproval`), `RunState` (`Submitted`, `Working`, `Waiting`,
`AwaitingApproval` (**new**, slice 5), `Done`, `Failed`, `Cancelled`; `waits_for_the_person()` is `Waiting` or
`AwaitingApproval`), `ApprovalRequest { call_id, tool, question, arguments }` and `Decision` (`Approve`,
`Refuse(Option<String>)`, `Decision::refuse_because(reason)`: a closed enum, an approval is yes or no),
`ConversationId`, `ListQuery`, `Page<T>`, `Limits`, `EngineEvent`, `RunEvents` and `EngineError`, which implements
`adam_error::Classify`: decide from the class. No A2A or driver type is in a signature: a live event is adam's own
`adam_runtime::RunEvent`.

**`RunState` is `#[non_exhaustive]`**, and slice 5 added `AwaitingApproval` to it: a host that matched it with a `_`
arm, as this page asked, still compiles, and its `_` arm now receives an approval. `EngineError` gained
`NotAwaitingApproval { run, call_id, state, awaited }` (`Rejected`), and `EngineEvent` `ApprovalAsked` and
`ApprovalAnswered`; both enums are `#[non_exhaustive]`. **Breaking** only for code that builds a `RunInfo` with a
struct literal, which the crate's `#[non_exhaustive]` already forbids outside it: none.

**The engine's own API is the supported one.** The crates it re-exports (`adam_a2a_runtime` and the others) are
there for the types a host passes in (`AgentDef`, `DynModel`, `DynStore`, `SecretSource`), not as a second way in.

**What the host gives.** The store (`DynStore`: `adam_store_sqlite::SqliteStore::open(path)` for a file of the
application's own that outlives the process, or `adam_core::MemoryStore`; the engine depends on neither, so the
host brings the one it chooses), the agent's definition (`AgentDef`, from `include_agent!` or a folder),
the model (`DynModel`, with its credentials: ADR 0047 decision 4, [ADR
0058](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md)), the
deployment's profiles (`ModelProfiles`, `EngineBuilder::models`: what each model takes as a reasoning effort, the
preset it starts from, its output cap and its `contextWindow`, ADR 0063, ADR 0064 and ADR 0088; without them an
agent whose file sets an effort or a preset is refused, fail closed), and, for an embedded agent whose file sets none, the root's reasoning level
(`EngineBuilder::reasoning_effort`, a `ReasoningEffort`; the folder's key wins). If the agent's files name secrets,
a `SecretSource` too. The profiles reach the model client as well: for an alias the host's client has no profile
of, the engine answers its window with the profile's `contextWindow`, over the window the client was configured with
(`adam_model::resolve_context_window`), for the history budget, the output cap's clamp and each `usage/v1` report,
so the host does not give its client the same profiles. A client's own profile of an alias wins whole (its requests
are sent by it); the reasoning wire and extra body are still the client's own (`OpenAiCompatible::with_profiles`).
The engine reads no environment variable, no key and no file it was not
given. `default_secrets()` is `adam_core::NoSecrets`, which refuses every name (ADR 0047 decision 5), and the
builder's source replaces whatever source the definition had.

**Defaults** (`Limits`, `#[non_exhaustive]`: set its fields on `Limits::default()`): `concurrency` 4 runs stepped at
once, `max_parallel_tools` 10 tool calls of one turn at once (an agent's file may lower it), `lease_ttl` 30 s (zero
is refused), `event_capacity` 256 live events in the ring (1 to 65 536; the channel rounds it up to a power of two),
`worker_id` `None` (a random id at every start; `Some("")` is refused), `retry` `RetryPolicy::default()` (5 attempts, 1 s
to 60 s: the runtime's policy, for a transient failure that names none of its own, such as a model provider's outage;
a folder's `retry:` and a tool's own policy win for their tools, [ADR
0061](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0061-a-step-names-its-retry-policy.md)), `sessions` `SessionLimits::default()` (16 child sessions open
and 4 working at once in a conversation, 20 rounds each; the agent's file may lower them; it replaces what the definition was given with `AgentDef::session_limits`). `Limits` is `Clone` and `PartialEq`, no longer
`Copy` (it holds the id) nor `Eq` (the policy's factor is a float).

**Schedules** ([ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)): a folder's `schedules/` run in the
engine as in `adam-agent`. `start` registers the agent's scheduler (`adam_schedule::SchedulerAgent`, whatever the folder
holds, so a scheduler a folder dropped is stepped to its cancel) and reconciles before the worker starts: a schedule
added is started, one changed is replaced, one dropped is cancelled. Each due time fires one run of the agent, the
prompt as a person's message, which nobody answers (a question ends the call instead of parking). A firing is nobody's
message, so it is no caller's run and not in `list`, but the host owns the store and sees it all the same (#289):
`firings` lists them with their trigger (`adam_schedule::Trigger`, re-exported as `adam_engine::adam_schedule`), and
`get`, `events`, `cancel`, `files` and `file` reach one. `steer` and `answer` do not (`NotFound`): nobody talks to a
firing, and its conversation (`adam_schedule::fired_conversation_id(agent, schedule, due)`) is not one to `send` to. The
binaries are unchanged: an A2A caller still sees no firing. A reconcile that
fails ends `start` with `Schedules`; on a retryable class, call `start` again.

**A fixed worker id makes a restart claim its old runs at once; it is opt-in.** With `worker_id: None` the engine
releases nothing, so engines that share a store never take each other's leases, and a restarted engine waits up to
`lease_ttl` for the runs its last process was stepping. With `Some(id)` the host promises that **no other live engine,
in any process, uses `id` on this store**, and `start` releases every lease `id` holds (`Store::release_worker_leases`)
before the worker starts, so those runs are claimed at once (a store that does not implement the release, whose
default does nothing, still waits). Set an id only for a store no other engine shares, such as a store per install.
The SQLite store needs none: its lock allows one process per file, and `start` clears every lease the file holds,
so a restart claims its runs at once with the default too (one engine per file, above). A
broken promise steps a run twice, its tools included: the release takes the other engine's leases, and both renew
under the same id.

Within one process, `start` refuses a second live engine with the same id on the same store (`WorkerIdInUse`,
`Rejected`: shut the other down, or give this one another id); it cannot see other processes. The id is free again once
the first engine's worker task has ended: when `shutdown` returns, or shortly after the last `Engine` is dropped (the
abort takes effect at the task's next poll, so a `start` just after can still be refused). The steps the worker spawned
are aborted with it, not waited for: a tool that ignores cancellation (blocking code, a task of its own) can still run
once the id is free, so a host that restarts in the same process calls `shutdown` first.

**Inside.** Every call is what the A2A server does for one caller: `RuntimeTaskBackend` of
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md), as the subject `adam-engine` (a steer with `steer/v1`
activated), so follow-ups, steering, answers and continuations have one implementation. A conversation is a
context; a send to one names its latest run in `referenceTaskIds`, which the backend continues once it has ended.
`answer` sends the plain follow-up, which the backend takes only from a waiting run.

**A killed process resumes its run** on the SQLite store: the next process to open the file finishes it, without
running a committed step again (`tests/resume_process.rs`, below). With SQLite no fixed `worker_id` is needed: the
store's lock on the file proves the killed process is gone, and `start` (the store's `migrate`) clears every lease the
file holds. So run **one engine per SQLite file**: that clearing takes the leases of a live engine of the same process
too, and a second engine on the file, or an in-process restart without `shutdown`, would step the first one's runs
again.

**A file the agent hands over** (a tool's file artifact) reaches the events without its bytes (below); `files(run)` lists
the run's files and `file(run, sha256)` reads one's bytes from the store. **Not yet**: the backend is given the engine's ring too, and its A2A streaming path (`TaskBackend::subscribe`) builds a file part from a live
event's bytes: the engine never calls it, and a future caller that streams a task through it must read files from the
store, since the ring withholds them.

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

## `uploads/v1`

The engine has no HTTP surface, so it lists no agent card and applies no `uploads/v1` itself: the extension (a presigned `PUT` the
orchestrator's thread tools give for a file too large for a message) belongs to a process that serves A2A. A host that embeds the
engine and serves A2A itself lists [`ExtensionConfig::uploads`](../adam-a2a/src/extensions.rs) (`adam-a2a`) on its card, reads the
folder's `limits.max_inline_upload_bytes` from the definition (`AgentDef::manifest().frontmatter.limits`), and makes the request to the
bucket itself; the engine neither signs nor sends one. `adam-agent` and `adam-coder` do this through `adam-service`
(`UPLOADS_INLINE_MAX_BYTES`, the folder's limit wins).

## A run's events

```rust
use futures::StreamExt;
use adam_engine::EngineEvent;

let mut events = engine.events(turn.run).await?;          // subscribed when this returns
while let Some(event) = events.next().await {
    match event? {
        EngineEvent::Live(event) => show(event),           // adam_runtime::RunEvent: a step, a text piece, ...
        EngineEvent::Behind { skipped } => {}             // the reader lost live events; a fresh read follows
        EngineEvent::Snapshot(info) => redraw(info),       // the run as the store has it now
        EngineEvent::Resources(report) => {}               // what the pools hold, at most every 2 s (ADR 0065)
        EngineEvent::Ended(info) => done(info),            // the last item: Done, Failed or Cancelled
        _ => {}                                            // EngineEvent is #[non_exhaustive]
    }
}
```

* **The store is the truth** (rule 5: a notification is never the truth). A live event is a prompt: a `Status` makes the
  stream read the run, and `Ended` is that read; with no event for 2 s it reads the run anyway, so an end nobody
  announced is not missed.
* **How it ends.** With `Ended`, the last item; or with one `Err`, then nothing: `EngineError::Stopped` (`Rejected`)
  once the worker has stopped and the run has not ended (after `shutdown`, at once rather than at a poll; when every
  `Engine` is dropped; when the worker failed), since nothing would step it; `NotFound` if the run is gone; or the
  store's error when a read fails. Call `events` again on a live engine to go on.
* **Approvals.** `ApprovalAsked` and `ApprovalAnswered`, read from the store: see [Approvals](#approvals).
* **Bounded whatever the reader does.** The runtime emits into one ring (`tokio::sync::broadcast`) of `event_capacity`
  events, every run's, one copy shared by every reader. A reader that does not keep up holds nothing more: the ring
  overwrites its oldest events, and the reader learns it on its next read, `Behind { skipped }` (how many events of the
  engine it missed, **every run's**: a quiet run beside busy ones can get `Behind` with none of its own events lost), then
  at once `Snapshot(RunInfo)` read from the
  store, or `Ended` if the run is over. The live events after a `Snapshot` may have been emitted before it: take a text
  piece by its `offset` and a step by its `id`. A stream holds besides the run's recent events it started with (the
  runtime's replay: at most `REPLAY_EVENTS_PER_RUN`, 64, of the run, within its 16 MiB for every run, see
  [`adam-runtime`](../adam-runtime/README.md#a-late-subscriber)) and at most four items. So a reader that reads only
  after its run is over gets at most `REPLAY_EVENTS_PER_RUN + event_capacity` live events (80 with a ring of 16), then
  `Behind`, then `Ended` with the whole output.
* **The resource report.** While the run works, at most every 2 s the stream carries one
  `EngineEvent::Resources(ResourceReport)`: each pool's ceiling (`adam_budget::Limit::Unlimited` when the deployment set
  none, never zero) and what it holds, the token bucket when the budget meters tokens, and the host's device readings
  when it pushed a device. It is sent when the run is not over and the 2 s since the last one have passed, so a busy run
  hears it even when its own events never stop. `Engine::resources()` is the same report on request, for a host that
  shows it. It names no person, run or conversation (ADR 0065 decision 9).
* **What an event weighs.** A text piece is at most 1 KiB (`MAX_TEXT_DELTA_BYTES`), a step's end about 12 KiB of input and
  output. **A file artifact's bytes are taken out** before the event enters the ring (the engine's sink; a file can be
  4 MiB): its `name`, `mime_type` and `filename` are kept, `bytes` is empty, and `data` (`null` for a file in the
  runtime's own events) says what was withheld, `{"withheld": {"bytes": <len>, "sha256": "<hex>"}}`, which
  `WithheldFile::of(&event)` reads (`len`, and the `sha256` that `Artifact::file_sha256` gives). Every file of an
  engine's events says it, an empty one too (`len` 0), so a stripped file is never taken for an empty one. The file is
  durable with the run.
  Not bounded by the engine: a `Custom` event's payload and a JSON artifact's `data`, which are what the agent's tools
  make.
* **Unknown and ended runs.** `events` of a run the engine does not have is `NotFound`, at the call. A run that has
  already ended gives `Ended` at once and nothing else.
* **It does not keep the engine alive.** Drop every `Engine` and the worker stops as a killed process would; an open
  stream ends then, with `Stopped`.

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
| [`adam-assembly`](../adam-assembly/README.md) | `remote`: no remote (`a2a:`) subagents, so no A2A client, HTTP client or TLS; `bind` refuses one with `Error::RemoteNotEnabled` ([Without remote subagents](../adam-assembly/README.md#without-remote-subagents-feature-remote)) |
| [`adam-runtime`](../adam-runtime/README.md), [`adam-llm-agent`](../adam-llm-agent/README.md), [`adam-core`](../adam-core/README.md), [`adam-agent-fs`](../adam-agent-fs/README.md), [`adam-model`](../adam-model/README.md), [`adam-error`](../adam-error/README.md), [`adam-budget`](../adam-budget/README.md), [`adam-device-state`](../adam-device-state/README.md), [`adam-code-tools`](../adam-code-tools/README.md), [`adam-schedule`](../adam-schedule/README.md), [`adam-macros`](../adam-macros/README.md) (`#[tool]`, only the proc-macro crate: `proc-macro2`, `quote`, `syn`) | nothing: they have no server parts |

It also depends on `a2a-lf` (the A2A types, data only: ADR 0047's confirmed decision 1), `tokio` (`rt`, `sync`,
`time`), `futures` (the `Stream` of a run's events), `async-trait` (the engine's event sink), `serde_json` (what a
withheld file says), `thiserror`, `uuid` and `tracing` (a firing whose state cannot be read is left out of
`firings` with a warning, as `list` leaves out a task). `adam-llm-agent` is taken with the feature `schema`
(`schemars` for `#[tool]`'s `JsonSchema` derive), which is otherwise opt-in.

## The phone targets

CI job `phone-targets` runs `cargo check -p adam-engine --locked --target aarch64-linux-android` and
`--target aarch64-apple-ios` on every pull request, on a Linux runner. The targets are type-checked, not linked
(no NDK, no Xcode, no device): a dependency that does not compile for a phone fails the job.

## The dependency check

`tools/embedded-deps/check.sh` (CI job `embedded`, part of the required `lint`):

* builds `adam-a2a`, `adam-a2a-runtime`, `adam-ui` and `adam-assembly` with their defaults off and with each feature
  alone, tests included, and this crate, under `clippy --all-targets -D warnings`;
* fails when a dependency turns a gate back on in its crate's own build without defaults (`cargo tree -e features -i`;
  `adam-assembly`'s tests depend on `adam-agent-fixture`, which depends on `adam`, which depends on `adam-assembly`);
* fails when this crate's tree (`cargo tree -e normal --target all`, so a Windows- or macOS-only dependency is seen
  from Linux too) holds any of: `axum`, `hyper`, `h2`, `reqwest`, `ureq`, `curl`, `curl-sys`, `tower-http`, `warp`,
  `actix-web`, `tonic`, `tokio-tungstenite`, `a2a-server-lf`, `a2a-client-lf`, `utoipa-swagger-ui`, `sqlx`,
  `sqlx-core`, `tokio-postgres`, `postgres`, `mongodb`, `rusqlite`, `libsqlite3-sys`, `diesel`, `redis`, `kube`,
  `k8s-openapi`, `rustls`, `aws-lc-rs`, `aws-lc-sys`, `ring`, `openssl`, `openssl-sys`, `native-tls`, `rmcp`. Not
  `mio`: tokio's process support needs it, and the tools (slice 6) run commands;
* runs the split crates' unit and integration tests with their defaults off, and their docs under `-D warnings`;
* `self-test` proves it: it plants `axum`, then `rustls`, in this crate's manifest (in the working tree, put back after),
  and turns `adam-ui/thread-tools`, `adam-a2a-runtime/push` and `adam-assembly/remote` back on; each must fail the
  check and be named (`rmcp`, `axum`, `reqwest`). The
  files are put back on any exit, a failure or an interrupt included.

## Features and environment

No Cargo features, no environment variables. The example reads `MODEL_BASE_URL`, `MODEL_API_KEY` and `MODEL` (its
`main.rs`, not the engine), and `tests/resume_process.rs` reads `ADAM_ENGINE_TEST_RESUME_CHILD` and `ADAM_ENGINE_TEST_RESUME_FIXED_ID` in the child it starts.

## Tests

`tests/engine.rs`, over `MemoryStore` and `adam_model::MockModel` (wrapped so that one model call waits at a gate);
every wait is bounded by `tokio::time::timeout`:

* `send_starts_then_continues`: the second send is a new run in the same conversation (`Continued`), and the
  model's second request holds the first exchange; a conversation the engine never started is `NotFound`;
* `a_send_to_a_working_run_steers_it` (`Steered`, the same `Say` twice read once),
  `a_send_to_a_waiting_run_answers_it` (`Answered`, then `Done`), `a_repeated_say_starts_nothing` (`Repeated`);
* `a_steer_to_an_ended_run_is_refused` (`Finished`), and an unknown run is `None`;
* `steer_reaches_a_working_run`: a message sent while the model writes the answer is read before the run ends;
* `a_say_carries_the_persons_envelope_to_every_model_call`: a `Say` with a device's envelope gives it to the run's model
  requests (its id, the `nonce`, readable), the conversation's next run and a `Say` without one carry none;
* `answer_resumes_a_question`: `ask_user` parks the run with its question, `answer` resumes it to `Done`, and an
  answer to the working run is `NotWaiting` (`Rejected`) and reaches nothing;
* `cancel_ends_a_waiting_run`: idempotent, and the cancelled run takes no answer;
* `list_pages_newest_first`: pages, a conversation's runs alone, a token of another query refused;
* `shutdown_refuses_new_work_and_reads_go_on` (a send, a steer and an answer are `Stopped`);
* `a_dropped_shutdown_stops_the_worker`: a timed-out `shutdown` aborts the worker, so the run's lease runs out;
  `concurrent_shutdowns_both_wait_for_the_worker`;
* `a_deployment_with_no_limits_reports_unlimited_not_zero`: an engine with no admission reports every pool as
  `Limit::Unlimited` and holds nothing — an absent limit is not a limit of zero — and reports no device;
* `the_report_carries_the_pools_held_and_the_devices_readings`: with a `LocalAdmission` and a `FakeDevice`, the report
  carries a pool's `AtMost` ceiling, what a held permit holds (back to zero once dropped), the `Unlimited` pool beside
  them, and the four readings;
* `a_working_run_hears_the_resource_report`: a run held in its first model call has a `Resources` event after 2 s, with
  the report's fields, and finishes once released;
* `events_follow_a_run_to_its_end`: a reader that keeps up hears the tool's step and the text live, then `Ended(Done)`
  with the output, once, and nothing after it;
* `a_slow_reader_stays_bounded`: a ring of 16 and a reply of 256 KiB (256 pieces); the reader reads only after the run
  is done, and gets at most `REPLAY_EVENTS_PER_RUN + 16` live events, `Behind { skipped > 0 }`, then `Ended` with the
  whole output read from the store;
* `a_reader_behind_a_running_run_gets_a_snapshot`: the same ring, a reply of many pieces and then a question; the
  reader reads once the run waits, gets `Behind`, then a `Snapshot` (`Waiting`, the question), and after the answer
  follows the run live to `Ended(Done)`;
* `events_of_an_unknown_run_and_of_a_finished_one`: `NotFound` at the call, and `Ended` alone;
* `a_stream_ends_stopped_after_shutdown`: a stream on a waiting run, and one opened after `shutdown`, end with
  `Stopped`, under a second, not at a poll;
* `a_dropped_engine_resumes_its_run`, the in-memory stand-in for a killed process: two engines over one `MemoryStore`
  (`Arc`) on the lease-expiry path, a random worker id each (the default) and a lease of 300 ms: engine A dropped while
  its run's second model call is in flight (its worker aborted, its open stream ended with `Stopped`), and engine B,
  its script written before its worker starts, finishing the run once A's lease runs out; B's model is called once, its request holds the tool's result once and
  ends with it, and B's
  stream, opened while B's first model call waits at a gate (so it starts with all B did since it claimed the run),
  shows the tool's step never run again: the committed step is kept. `tests/resume_process.rs`, below, is the real
  proof, a process killed with `SIGKILL`, on the SQLite store;
* `a_restarted_engine_claims_its_old_runs_at_once`: A, with the fixed id `restarted` and a lease of an hour, is dropped
  mid-step, and B, the same id on the same store (started once A's worker has ended and freed the id), finishes the
  run within 5 s, which it cannot do without the release; `an_empty_worker_id_is_refused` (`Some("")`, `Invalid`);
* `two_default_engines_on_one_store_do_not_take_each_others_leases` (`None` twice) and
  `two_engines_with_their_own_ids_keep_their_own_leases` (`engine-a`, `engine-b`): two live engines on one store, A's
  run in flight under a lease of an hour; after B's start it is still leased and `Working`, B's model sees only B's
  run, and each engine steps its own run once;
* `a_second_live_engine_with_the_same_id_is_refused`: `WorkerIdInUse` (`Rejected`) on the same store; the same id on
  another store starts, and on the first once A has shut down;
* `a_folders_command_is_expanded`: `/greet Ada Lovelace` reaches the model as `commands/greet.md`'s template, `$1` read
  as `Ada`, `commands()` lists it with its description and hint, and an unknown `/wave Ada` reaches the model as typed;
* `a_file_the_agent_hands_over_is_read_by_its_digest`: a host's tool (`EngineBuilder::tools`, an `FnTool`) returns a
  file; its event withholds the bytes and says their SHA-256, `files` lists it under the same digest, `file` answers its
  bytes, another digest is `None`, and a run the engine has not is `NotFound` to both;
* `a_host_tool_named_as_the_engines_is_refused`: a host's `ask_user` is `DuplicateTool` (`Invalid`) at `start`;
* `a_folders_schedule_fires_the_agent`: a folder with `schedules/soon.md` (`after: 1s`) fires a run of the agent, in
  the store, whose model is given the prompt; it is in no `list`, and `firings` lists it, `Done`, with its output and
  trigger, as `get` answers it, and `files` reaches it;
* `a_host_lists_and_cancels_a_working_firing`: schedules `a` and `ab` fire, one held at the model; `firings` pages them
  one at a time, filters by schedule (`a` never lists `ab`'s, each `total` 1) and refuses a token of another query; a
  done firing is `Finished` to `cancel`; the schedulers are not reached by `get`; `steer`, `answer` and a `send` to a
  firing's conversation are `NotFound`; `cancel` ends the working one `Cancelled`, its `events` end with it, and a
  second `cancel` answers it as it is; and, in `src/engine.rs`, `a_firing_page_token_reads_back_and_refuses_another_query`;
* `a_host_starts_lists_and_closes_a_child_session`: `helpers` lists the folder's `planner`; an unknown helper is
  `Invalid`; a kept-open session's first round is in its own conversation, the same start again is `Repeated`, and the
  parent takes no turn; `sessions` lists it `Idle` after round 1; a `send` to it is round 2 (`Continued`), again
  `Repeated`, and `list` has both rounds; `sessions` of the session's conversation and `close_session` of the parent's
  are `Invalid`; `close_session` closes it and a later `send` is `Refused`; an agent without a subagent has no helper,
  and `start_session` and `close_session` are `Invalid` there;
* `the_hosts_session_limits_refuse_a_session_too_many`: `Limits::sessions` of one open session refuses a second start,
  once the first is idle, with `Refused` (`Rejected`) for the open ones, and `sessions` lists one;
* `the_hosts_retry_policy_governs_a_transient_failure`: `Limits::retry` of two attempts gives a transient model failure
  up after two calls, not five;
* `the_deployments_profiles_reach_an_engines_agent`: `EngineBuilder::models` with a profile that declares `low` and
  `high`, its own `reasoningEffort: low` and `maxOutputTokens: 100000` makes the model's first request ask for
  `low`, and the cap is clamped to 80,000 by a 200,000-token window (200,000 − 20,000 margin − half the window for
  the history, which the 200,000 default does not fit); a hand-built profile (the loader refuses a file whose cap is above its limit) with
  `maxOutputTokens: 64000` and `maxOutputTokensLimit: 32000` asks for 32,000 (the mock used directly, not through
  `Rig`: `GateModel` forwards no `context_window`);
* `the_profiles_window_reaches_a_client_without_profiles`: `EngineBuilder::models` with `contextWindow: 200000` and
  `maxOutputTokens: 100000`, over a client with no profiles told a 1,000,000-token window for the alias: the run's
  `usage/v1` report carries 200,000 and the cap is clamped to 80,000 (ADR 0088, slice W1 amended 2026-11-28; the unit
  tests of `src/profiled.rs` pin the precedence: the client's own profile wins whole, a profile without a window falls
  through to the client's);
* `the_builders_level_is_the_roots_and_the_file_wins`: `EngineBuilder::reasoning_effort(high)` with a folder
  `model_preset: quick` (a preset at `low`) asks for `high`; a folder `reasoning_effort: low` beside the same
  builder value asks for `low`;
* `the_builders_level_wins_over_the_profiles_own`: a profile with `reasoningEffort: low` and
  `EngineBuilder::reasoning_effort(high)` asks for `high`;
* `the_builders_level_never_reaches_a_subagent`: a root at `high` (profile `[high]`) with a subagent on another
  alias whose profile declares only `[none]` starts, the root's calls ask for `high`, and the child's request asks
  for none — it fails if the `parent.is_none()` guard is dropped from the seat;
* `a_level_the_models_profile_does_not_take_stops_start`: `reasoning_effort(max)` against a profile that declares
  `low` and `high`, and a folder's `reasoning_effort` with no profiles at all, are `EngineError::Agent`
  (`AssemblyError::ReasoningEffort`, class `Invalid`), the first with `set_by == EffortSource::Folder` — the
  builder's value is reported as the agent's own `reasoning_effort`;
* `a_preset_the_profiles_do_not_declare_stops_start`: a folder `model_preset: quick` with no `.models()` is
  `EngineError::Agent` (`AssemblyError::UnknownModelPreset`, class `Invalid`);
* `start_refuses_what_it_cannot_build` (a zero lease and a ring of 0 or over 65 536 too; it passes alone and with
  `--features adam-assembly/mcp,adam-assembly/remote`, the set CI's workspace build unifies) and `start_outside_a_tokio_runtime_is_refused`: fail
  closed.

`tests/example.rs` drives the example's `app::run` (`#[path]`) with lines typed one at a time, each once the transcript
shows what the last did, over `MemoryStore`, the example's own agent folder and a scripted model:

* `the_example_chats_streams_and_answers_a_question`: the whole transcript, line for line: a send whose reply is on
  the screen while the model has not written its second half, `[done]`, a question answered with `/answer`, `/list`
  (two runs, the latest first) and `/quit` (`bye`);
* `the_example_steers_refuses_an_early_answer_and_cancels`: `/answer` to a run that works is refused (`Rejected`) and
  reaches no model request; `/steer` does, and the run takes another step to read it; `/cancel` with no open run is
  refused by the example, and ends a waiting run `[cancelled]`;
* `the_end_of_the_input_waits_for_the_run`: an input that ends while the model has not answered still gets the whole
  reply, `[done]`, then `bye`; one that ends after a question gets the question, then `bye`;
* `quit_during_a_step_says_it_waits_for_it`: `/quit` while the model works prints the stopping line, then `bye`;
* `the_example_asks_before_saving_a_note`: with the example's tool and hook, the approval is printed, `/approve` saves
  the note once (`[approved]` before the model's next words), `/deny not now` saves nothing and the model reads
  `They answered: not now`, and `/approve` with no open run is refused by the example; the whole transcript, the place
  of `[refused]` among the model's words aside (a no is not journaled).

`tests/approval.rs` (ADR 0047 slice 5's proofs), a host's `effect` tool that counts its runs and a hook that asks
before it:

* `a_yes_runs_the_same_call_once_across_restarts` (Unix: the SQLite store, three engines over one file, one after the
  other): A parks on the approval (`AwaitingApproval`, the request with its call, tool, question and arguments; the
  tool not run) and is dropped; B shows the same approval without asking the hook, its stream starts with
  `ApprovalAsked`, takes `approve(.., Approve)`, runs the call (`ApprovalAnswered { approved: true }`) and is dropped
  while its next model call waits; C finishes the run. The tool ran once, the hook asked once, and C's one model
  request holds the call's result once;
* `a_replay_never_asks_twice`: a `FaultyStore` (`adam-store-testkit`, a dev-dependency) loses the commit of the park; the transition runs again from the
  journal and parks without asking the hook; a reader that reads at once hears the lost attempt's ask and takes it for
  no answer, hears `ApprovalAsked` once over more than a poll of the store, then `ApprovalAnswered { true }` and the
  end; the tool ran once;
* `a_no_refuses_the_call_and_the_run_goes_on`: with a redactor (`EngineBuilder::step_io`), the request shows the
  scrubbed arguments and question; `Decision::refuse_because("not that file")` never runs the call, the model reads
  `They answered: not that file`, the run ends with its answer, the stream says `ApprovalAnswered { false }`, and no
  event of the stream holds the secret;
* `a_refusal_that_says_ok_is_still_a_no`: `refuse_because("OK")` runs nothing; the model reads `no: OK`;
* `an_answer_for_another_call_or_no_approval_is_refused`: another call's id (`NotAwaitingApproval`, `awaited` the
  real one, nothing delivered), a run that works and one that waits on `ask_user` (`awaited: None`), an ended run
  (`Finished`) and an unknown one (`NotFound`); and `send` of `Yes.` to the conversation is `Answered` and runs the call.

Each was seen failing once against a change that breaks what it holds (an approval sent as `no`, no approval read
from the head, the approval said at every read, a refusal sent as `yes`, the raw arguments shown, an `ok` reason sent
as is, no check of the call id, a `send` to an approval delivered as a steer, a no read from an absence), then
passing.

`tests/resume_process.rs` (Unix), `a_killed_process_resumes_its_run`, on a SQLite file in the test's own directory
(`adam-store-sqlite`, a dev-dependency only, so the embedded tree is unchanged): the test runs its own binary again as
a child (`ADAM_ENGINE_TEST_RESUME_CHILD`, read by this test only, names the store's directory), which sends a message
whose model blocks once the run's first step (a `plan_work` call) is committed and says so in a file; the parent kills
it with `SIGKILL`, opens the same store, and its engine finishes the run. The child's lease is an hour, so the parent
finishes in time only because the lease is let go when it opens the store. It runs twice: with the engine's default,
a random worker id, where the store's `migrate` clears the dead process's leases (its file lock proves the process is
gone); and with the fixed id `resume-test` in both halves (`ADAM_ENGINE_TEST_RESUME_FIXED_ID`), which checks the two
work together (the clearing runs first, so this run does not prove the release itself:
`a_restarted_engine_claims_its_old_runs_at_once` does). Each time the parent's model, scripted for the next step only, is called once, and its request
holds the tool's result once and ends with it, which fails if the committed step was lost.

In `src/`: `a_name_the_environment_has_is_refused_by_the_engines_default` (slice 2's proof),
`the_sink_keeps_file_bytes_out_of_the_ring` and `a_withheld_file_says_its_length_and_digest` (a file's event reaches a
reader with its name, its length and SHA-256 and no bytes, an empty file says it is one, every other event is as it
was), `the_engines_runtime_withholds_file_bytes_from_the_ring_only` (the chat agent's tools make no file, so a stub agent
makes one on the runtime `start` builds, `runtime_with_ring`: the ring has the bytes withheld, the committed record has
them all), and
`every_backend_refusal_keeps_its_class` and `a_refusal_for_the_state_says_the_state_it_read` (the races a test cannot
make happen on cue).

## See also

[ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md),
[ADR 0058](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md),
[`docs/how-to/embed-in-an-app.md`](../../docs/how-to/embed-in-an-app.md),
[`docs/how-to/embed-adam.md`](../../docs/how-to/embed-adam.md).
