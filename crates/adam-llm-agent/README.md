# adam-llm-agent

`LlmAgent`: a reusable, durable model/tool-calling loop on `adam-runtime`.

An `adam_runtime::Agent` over [`adam-model`](../adam-model/README.md) (`DynModel`) and [`adam-runtime`](../adam-runtime/README.md). Every model call and tool call is a journaled `Ctx::step`, so a restarted worker replays and never repeats a side effect. [`adam-a2a-runtime`](../adam-a2a-runtime/README.md) serves it over A2A; [`adam-coder`](../adam-coder/README.md) is built on it.

Features: `schema` (off by default) adds `schemars` 1.x: `spec_for`, `ToolSpecExt`, `FnTool::builder`. No environment variables.

## Parts

- [Metrics](docs/metrics.md)
- [Steps](docs/steps.md) and [step labels and progress](docs/step-style.md)
- [A run parked on a provider's job](docs/model-job.md) and [when a job expires](docs/model-job-escalation.md)
- [Which urgency a run asks for](docs/urgency.md)
- [Off-peak hours](docs/off-peak.md)
- [Small features](docs/small-features.md): `current_time`, files by id, `session_send`, eager tools
- [The built-in reviewer](docs/reviewer.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-llm-agent/README.md).
