# adam-llm-agent

`LlmAgent`: a reusable, durable model and tool-calling loop on top of `adam-runtime`.

An `adam_runtime::Agent` over [`adam-model`](../adam-model/README.md) (`DynModel`) and [`adam-runtime`](../adam-runtime/README.md). Every model and tool call is a journaled `Ctx::step`, so a restarted worker replays and never repeats a side effect. An agent is instructions, a model and a toolset.

[`adam-a2a-runtime`](../adam-a2a-runtime/README.md) serves it over A2A. [`adam-coder`](../adam-coder/README.md) is built on it.

## Pages

- [Steps](docs/steps.md) and [step style](docs/step-style.md): how a tool call is reported and drawn.
- [Sources](docs/sources.md): the pages an answer rests on.
- [Metrics](docs/metrics.md): tool and model instruments.
- [Model jobs](docs/model-jobs.md) and [escalation](docs/job-escalation.md): a run parked on a provider's job.
- [Urgency](docs/urgency.md) and [off-peak hours](docs/off-peak.md): how long a call may wait.
- [Built-ins](docs/built-ins.md): `current_time`, files, session messaging, tool sources.
- [The reviewer](docs/reviewer.md): the promotion judge.
- [The store load test](../../docs/how-to/testing/store-load.md): `examples/store_load.rs`, many runs over a scripted model.

## The summary prompt

`LlmAgentBuilder::compaction_prompt` replaces `COMPACTION_TURN`, the built-in words that ask for the summary of a
history near its budget. The rest of the request stays the run's own (`tests/compaction.rs`). A folder sets it with
[`subagents/compaction.md`](../../docs/reference/agent-files/compaction.md).

## Features

| Feature | Default | What |
|---|---|---|
| `schema` | off | `schemars` 1.x: `spec_for`, `ToolSpecExt`, `FnTool::builder` |

No environment variables. See also [`adam-model`](../adam-model/README.md) and [`adam-error`](../adam-error/README.md).

Older sections (continuing a conversation, reasoning, hooks, child runs, limits, compaction, signed turns) are not in this README.
