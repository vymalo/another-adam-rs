# adam-llm-agent

`LlmAgent`: a reusable, durable model and tool-calling loop on top of `adam-runtime`.

An `adam_runtime::Agent` over [`adam-model`](../adam-model/README.md) (`DynModel`) and [`adam-runtime`](../adam-runtime/README.md). Every model and tool call is a journaled `Ctx::step`, so a restarted worker replays and never repeats a side effect. An agent is instructions, a model and a toolset.

[`adam-a2a-runtime`](../adam-a2a-runtime/README.md) serves it over A2A. [`adam-coder`](../adam-coder/README.md) is built on it.

## Pages

- [Steps](docs/steps.md) and [step style](docs/step-style.md): how a tool call is reported and drawn.
- [Metrics](docs/metrics.md): tool and model instruments.
- [Model jobs](docs/model-jobs.md) and [escalation](docs/job-escalation.md): a run parked on a provider's job.
- [Urgency](docs/urgency.md) and [off-peak hours](docs/off-peak.md): how long a call may wait.
- [Built-ins](docs/built-ins.md): `current_time`, files, session messaging, tool sources.
- [The reviewer](docs/reviewer.md): the promotion judge.

## Features

| Feature | Default | What |
|---|---|---|
| `schema` | off | `schemars` 1.x: `spec_for`, `ToolSpecExt`, `FnTool::builder` |

No environment variables. See also [`adam-model`](../adam-model/README.md) and [`adam-error`](../adam-error/README.md).

Older sections (continuing a conversation, reasoning, hooks, child runs, limits, compaction, signed turns) are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md).
