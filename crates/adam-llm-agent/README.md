# adam-llm-agent

`LlmAgent`: a reusable, durable model/tool-calling loop on top of
`adam-runtime`.

## Where it sits

An `adam_runtime::Agent` over the two ports it needs: [`adam-model`](../adam-model/README.md) (`DynModel`) and
[`adam-runtime`](../adam-runtime/README.md). Every model call and every tool
call is a journaled `Ctx::step`, so a restarted worker replays what
happened and never repeats a side effect. An adam-rs agent is then
instructions + a model + a toolset. It is served over A2A by
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md); the coder agent
([`adam-coder`](../../crates/adam-coder/README.md)) is built on it.

## Metrics (ANR-1454)

**`adam.tool.duration`**, a histogram of one tool call's latency in seconds, whose only label is `tool` — the
name the model called, measured **only when a tool or a source actually answered it**, so a name no tool resolves
creates no series. A name outside
[`adam_otel::labels::Name`](../adam-otel/README.md)'s alphabet is not measured either.

**`adam.llm.tokens`** and **`adam.llm.duration`** (ANR-1462): the tokens a model call was charged for, by `direction`
(`input` or `output`, the closed [`Direction`](../adam-otel/src/labels.rs) set) and by `model`; and the call's
latency in seconds by `model` — for a streamed turn, the time until the last piece was emitted. `model` is the **alias the call was made to** — one the deployment configured
(`MODEL_ALIASES_FILE` or `MODEL`), so the set is closed. ADR 0075 decision 3 names
`adam.model.alias_class`; nothing in the tree defines a class, so the alias is
recorded, as the ADR's 2026-11-28 amendment says.

`model` is checked against [`labels::Name`](../adam-otel/src/labels.rs) (`[a-z0-9._-]`, at most 64 bytes). An alias
outside that alphabet — an upper-case one, one with a `/` — records **nothing**: neither instrument, no
substitute label. ANR-1512 adds a
startup warning naming such an alias, not a refused boot.

Off with the rest: the instruments use `opentelemetry::global::meter`, a no-op meter when
`adam_otel::init` found no endpoint (ADR 0075). The tests assert each exported point carries exactly its declared
labels, and that a refused name produces no point.

## Steps

Every tool call is a **step** ([`RunEvent::Step`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#steps), the vocabulary of the orchestration
layer's `steps/v1`; [ADR 0007](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0007-progress-as-steps-and-streamed-text.md)). The agent reports the
step `tool:<call id>` as `running` before the tool runs and, after it, `completed`, `failed` (an error
result, a `Permanent` error, an unknown tool, a call whose arguments are not JSON, or a `Transient` failure the run retries) or `waiting` (the tool asked
the person with `NeedsInput`, or the run parked on a child run or a remote task); a `waiting` step ends when the
answer, the child's outcome or the remote task's result arrives (`completed`, or `failed`). The
step's `detail` never holds a tool's result.

The result and the arguments have members of their own ([ADR 0011](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0011-a-tool-calls-step-carries-its-input-and-output.md)):
the `running` report carries the call's arguments as `input`, and the report that ends the step carries what the tool
answered, or the error it ended with, as `output` (`{text, truncated?, bytes?, error?}`), so that a screen can open a step
and show "params, then output". The agent's [`StepIo`](src/step_io.rs) says how:

```rust
let agent = LlmAgent::builder("assistant", model, "alias")
    .step_io(StepIo::default().redact(move |text| redactor.scrub(text)))   // every string, before the cut
    .tool(my_tool)
    .build();
```

Redaction comes first (every string of the arguments, every key, and the result, so a cut cannot leave half a secret),
then the contract's bounds (4 KiB of input, 8 KiB of output keeping head and tail; `input_max` and `output_max` lower
them, never raise them). The default sends both with no redactor, so **an agent that holds secrets sets one**;
`StepIo::off()` sends neither. What the model is told is not touched: the copy for the observer is the cut one. A tool that
says how it is called (`Tool::step_style`'s label) is labelled so in the step; an MCP tool's `title` is its label
(`adam-mcp`). **Give every tool a label**: a step called `edit_file` is a name for the model, not a word for the person
([ADR 0027](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0027-every-tool-has-a-title-for-its-step.md)).

A tool chooses how its call is drawn with `Tool::step_style` (`StepStyle { kind, label, icon }`; the default is kind
`tool`, the tool's name as the label, no icon) and says more while it runs:

```rust
#[tool(step = "subagent", label = "Hand to the helper", icon = "agent")] // or `fn step_style` by hand
async fn delegate(ctx: &ToolCtx, task: String) -> Result<String, ToolError> {
    ctx.emit_progress("starting the helper").await;               // an update of the call's own step
    ctx.report_step(
        StepEvent::new(format!("acp:{}:1", ctx.call_id()), StepKind::Command, "npm test", StepState::Running)
            .with_icon(StepIcon::Execute),                       // runs under the call's step
    )
    .await;
    // ... and later the same id in `Failed`/`Completed`, with `.with_detail("1 failed")`
    Ok("done".into())
}
```

`report_step` puts the step under the call's own (`ToolCtx::step_id()`) unless it says `.under(id)` another step the
call reported; ids must be unique within the run, so put the call id in them. A step the call leaves open when it
returns is closed by whoever shows the tree. These replace the `Custom` events `tool_start` and `tool_end` and
the `Progress` of `emit_progress` that earlier versions emitted (a breaking change of the events, ADR 0007):
`tool_end`'s `ok` is `completed`, `error` and `transient_error` are `failed`, `needs_input` and `waiting` are `waiting`.
`adam-a2a-runtime` serves steps to a client that activated `steps/v1` and as lines of text to one that did not.

## A busy model

A model call the gateway answered with HTTP `429` and a `Retry-After` (`ModelError::ModelBusy`) is **not** retried by the
step's backoff. The run keeps its conversation, sets `Conversation::model_wait` with `busy` (`BusyWait`: `attempt`,
`max_attempts`, `retry_after_secs`), the reason `busy, you're in the queue` (`BUSY_REASON`) and parks on a timer for
**exactly** the wait the gateway said (not the 30 s backoff of other parks), then makes the same call again. Bounds
(`ModelParking`, set with `LlmAgentBuilder::model_parking`): `busy_attempts` waits at most (default `DEFAULT_MODEL_BUSY_ATTEMPTS`
= 5) and `busy_cap` in all from the first busy answer on the journaled clock (default `DEFAULT_MODEL_BUSY_CAP` = 2 min);
a wait that would pass the cap is not started. A `429` with no wait, or one past a bound, fails the run with
`model call failed: the model is busy ...; try again in a moment`. A cancel ends the park as it ends any wait and
no request follows; an answered call clears `model_wait`. A2A shows the task `working` with the reason and the metadata
`adam.wait: "model_busy"` ([`adam-a2a-runtime`](../adam-a2a-runtime/README.md#a-run-parked-on-the-model)). Tests:
`tests/model_busy.rs`.

## A run parked on a provider's job (ADR 0098, slice D3)

`LlmAgentBuilder::urgency(Urgency)` (default `Interactive`) says how long this agent's model calls may wait, `urgency_policy`
the deployment's ceiling, fallback and retention rule, and `job_poll(Duration)` the least wait between two polls (60 s).
When `adam_model::resolve` picks a mechanism other than the stream and the client has `jobs()`, the turn's call is a job:

| Step | Journal and state |
|---|---|
| submit | inside the turn's step `model:<turn>`, after the request is built: `find(key)` first when the client says it can look a job up by its key, else `submit(key, ..)` carrying the key; `key` is `<run>/model:<turn>`. The step's recorded result is `{"job": {"key", "id", "scope", "mechanism", "seen"}}` (a pending call, not an error) |
| park | `Conversation::model_job` (`turn`, `key`, `id`, `scope`, `polls`, `parked_since`, `wake_at`), in the head at `/model_job`; the run sleeps until the journaled clock (`ctx.now`) plus the poll interval, or what the provider suggested when longer. The conversation is as before the call |
| wake | the same step runs again and **polls once**: pending parks again, done is the call's answer (nothing after knows how it was made), a failure is the call's failure, `Cancelled` fails the run, `Expired` escalates (next row) |
| expired | `JobPoll::Expired` (a batch past its window) is **not a failure of the request**: in the same step the call is made again one level more immediate (`Urgency::more_immediate`), as `adam_model::resolve` serves that level under the deployment's policy with the nearest fallback. A job mechanism is submitted under the key `<old key>/up:<level>` and the run parks on the new job (`model_job` holds it, `polls` restarts); the stream is awaited in the step. Logged as a warning of target `adam_llm_agent::model_job`. With no level left it fails as a transient error. An expired job is never cancelled |
| too long | `UrgencyPolicy::job_max_wait` (else the mechanism's declared window) caps a run's wait on one job, measured from `model_job.parked_since`, which is journaled and so survives a restart. A wake that polls a job still pending past the cap **cancels it** (best effort, a failure is a warning) and escalates exactly as an expired job does; a job already finished is taken. The warning `reason` says so; no note is added to the usage report. The new job's cap starts at its own first park |
| cancel | `Agent::on_cancelled` cancels the job in `model_job` (best effort, once per cancel commit) |

A crash between the provider accepting a job and the step being journaled replays the submit with the same key: a provider
that finds jobs by key makes none, one that honours the key as an idempotency key answers the same id, and one that does
neither may keep **one duplicate job** (a warning is logged; it costs, never breaks the run). The answer to a job is dropped
as stale, like any answer, when a message arrived that it did not read. Tests: `tests/model_job.rs`.

A **tier** (`Mechanism::Tier`, flex or spot, ADR 0098 D7) is not a job: the turn makes one ordinary `complete` or `stream` call whose request carries the resolved urgency (`Deferred`), and the client retries "no capacity" within its budget and falls back by itself. The usage note is the client's when it fell back (it keeps what the call first asked for), else the resolution's.

### Which urgency a run asks for (ADR 0098, slice D10)

Every model call of a run asks for one urgency, chosen when the turn is built, **most specific first**:

| Level | Set by | Applies to |
|---|---|---|
| the code that built the agent | `LlmAgentBuilder::urgency(u)` | every run of the agent, a person's turn too: for a host that knows nobody waits |
| the agent's folder | `LlmAgentBuilder::folder_urgency(Some(u))` (the `urgency:` of its file; the assembly sets it) | a run **nobody waits on** only: a firing of a schedule and its children (`is_unattended`) |
| the default of a firing | `UNATTENDED_URGENCY` (`Deferred`) | the same runs, when the folder says nothing |
| otherwise | `Interactive` | a person's turn |

**The floor:** a folder never defers a person's turn, so a chat agent whose file says `urgency: bulk` still streams; only the
code that builds the agent can ask otherwise. The deployment's `urgency_policy` then caps the level (`ceiling`) and decides what
happens when the client cannot serve it (`fallback`: the nearest more immediate level, or a refusal of class `Unsupported`).
A call that ran more immediately than it asked, by the ceiling or because the client lacks the mechanism, writes the
`adam_model::urgency` log line and carries `Usage::urgency` (`asked`, `served`, `cause`) in its usage report; the `usage/v1` call report also says,
for every call that asked for more than the stream, `urgency` `{asked, mechanism, note?}` (`UsageEvent::urgency`, from the
resolution; a run that resumes on its job asks `resolve` again for the note); an interactive call carries nothing, and its
request is the one it was before. Nothing in the library asks a client for `Bulk` itself: the
promotion reviewer, memory refinement and labelling have no model call in this repository (see the
[environment](../../docs/reference/environment/02-the-model-gateway.md)). Tests: `tests/urgency_defaults.rs` (the default of a
firing, a folder that overrides it, the floor, the ceiling, a client that cannot defer, the `fail` fallback).

### Off-peak hours (ADR 0098, slice D8)

When a call resolves to `Mechanism::OffPeak` (the client was given the deployment's `MODEL_PEAK_HOURS`, `adam_model::OffPeakClient`),
the turn reads the journaled clock (`Ctx::now_journaled`) before it calls. Inside the peak hours it makes **no call** and parks
(`Flow::Sleep`) with the end of the peak window, `PeakHours::next_off_peak(now)`, as its wake time: that is the run's due time in the
store (ADR 0060), and the step event `off-peak:<turn>` says why. The conversation is as it was, so the wake runs the same turn, which
calls as any call does (and parks again if it woke inside a peak). Off-peak already, it calls at once. The clock is the journaled one, so
a replay computes the same wake. An `Interactive` call never waits (the floor), and a ceiling below `Deferred` makes the call stream
at once with the usage note. A job that expired and is asked again one level more immediate is made now, never held for off-peak
hours. With a client that serves both a tier and off-peak hours, `UrgencyPolicy::deferred_order` (`MODEL_URGENCY_DEFERRED_ORDER`) says which a deferred call takes: `TierFirst` (default) makes one tier request and never parks, `OffPeakFirst` parks for the hours. Tests: `tests/off_peak.rs`.

## Parallel tool calls

`subagent_start` without `wait` declares `access`; `Tool::cancel_remote` stops a cancelled run's remote task.

## The built-in `current_time` tool

Every agent has `current_time` (`src/clock.rs`): no arguments, answers
`{"epoch_ms": 1796878800123, "utc": "2026-12-10T05:00:00.123Z"}`. Always on, never behind a loader; an agent's own tool of
that name wins.

## Files by id

An inbound payload's `files` (`FILES_KEY`, at most `MAX_INBOUND_FILES`, each `{fileId, mediaType, name?}`) become `ContentPart::File` parts of the user message that carries them (start, continuing run, delivered message). Nothing is kept and no byte is here (`src/files.rs`).

## Session messaging (`session_send`, card C11)

`SessionSend::new(Arc<SessionInbox>)` messages another session of the same person, offered only when
a folder's `tools:` names it and off with `sessionSend: false`. It answers `delivered`,
`not_delivered` or `unreachable` with the id, never the reason. Tests: `tests/session_send.rs`.

## Tool sources: eager and loaded tools (ADR 0066, S2)

`Listing::eager` (`with_eager`, `is_eager`; a literal needs the field) names the tools a lean agent always gets.
`ToolCtx::source_ctx` serves a source's loader. A loaded tool a tracking source still holds is never journaled as
removed.

## Features and environment

| Feature | Default | What |
|---|---|---|
| `schema` | off | `schemars` 1.x as a dependency: `spec_for`, `ToolSpecExt`, `FnTool::builder`. Everything else in *API at a glance* is always available |

No environment variables.

## See also

[`adam-runtime`](../adam-runtime/README.md),
[`adam-model`](../adam-model/README.md),
[`adam-coder`](../../crates/adam-coder/README.md),
[`adam-error`](../adam-error/README.md).

## The built-in reviewer (ADR 0096)

`ModelReviewer::new(model, alias)` is the `Reviewer` the built-in promotion pass uses (the binaries give it the model `MEMORY_PROMOTION_REVIEWER_*` configures, else the deployment's; the other judge is an A2A delegate, `MEMORY_PROMOTION=a2a`): one model call per candidate lesson, no
tool, temperature zero. The model gets the candidate's text and counts (no id, no L1 label) as data and answers one JSON object,
`{"decision": "approve" | "reject", "reason": "..."}`. A model that cannot answer is `ReviewError::Unavailable` (the pass defers
the candidate), an answer that is not that object is `Malformed`, and nothing in the answer can change the lesson's text.

## Compaction (ADR 0044 slice 9)

## More

Read these sections, moved out on 2026-12-03, in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#api-at-a-glance)
- [Continuing a conversation](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#continuing-a-conversation)
- [Context and tool sources](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#context-and-tool-sources)
- [Usage](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#usage)
- [Sandbox time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#sandbox-time)
- [Reasoning](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#reasoning)
- [Streamed text](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#streamed-text)
- [Messages sent while the run works](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#messages-sent-while-the-run-works)
- [Cancel](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#cancel)
- [Announced answers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#announced-answers)
- [The plan](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#the-plan)
- [Child sessions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#child-sessions)
- [Child runs](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#child-runs)
- [Remote tasks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#remote-tasks)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#errors)
- [`doom_loop`, tool time limits](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#doom_loop-tool-time-limits)
- [Hooks around a tool call (ADR 0050, slice H1)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#hooks-around-a-tool-call-adr-0050-slice-h1)
- [`Ask` parks for the person's approval (ADR 0050, decision 12, slice H8)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#ask-parks-for-the-persons-approval-adr-0050-decision-12-slice-h8)
- [A hook may refuse a person's message (ADR 0050, slice H1b)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#a-hook-may-refuse-a-persons-message-adr-0050-slice-h1b)
- [Custom events a tool emits (ADR 0050, slice H5)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#custom-events-a-tool-emits-adr-0050-slice-h5)
- [The process's pools](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#the-processs-pools)
- [Limits and the closing turn](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#limits-and-the-closing-turn)
- [Signed turns (ADR 0068, slice T3a-1)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#signed-turns-adr-0068-slice-t3a-1)
- [The recorded request (ADR 0087, slice E3)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#the-recorded-request-adr-0087-slice-e3)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#tests)
- [The prefix holds (ADR 0044, slice 4)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#the-prefix-holds-adr-0044-slice-4)
- [Images in (ADR 0044)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#images-in-adr-0044)
- [Compaction (ADR 0044 slice 9)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md#compaction-adr-0044-slice-9-1)
