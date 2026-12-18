# adam-assembly

Bind an agent manifest to [`LlmAgent`](../adam-llm-agent/README.md)s. An agent written as files
(`agent/instructions.md`, subagents, skills, `mcp.json`; see [`docs/reference/agent-files.md`](../../docs/reference/agent-files.md))
is read into a manifest by [`adam-agent-fs`](../adam-agent-fs/README.md). This crate gives the
manifest its meaning at run time: the tools it names, the `{{placeholders}}` of its prompt, the model
it talks to and the state its tools need. Every mistake in that is found **when the process starts**,
with the agent and the file in the message, and never in the middle of a run.

## Parts

- [Where it sits](docs/where-it-sits.md), [more](docs/where-it-sits-2.md)
- [Use](docs/use.md)
- [The stages](docs/the-stages.md)
- [Run-time folders (no feature)](docs/run-time-folders-no-feature.md), [more](docs/run-time-folders-no-feature-2.md), [more](docs/run-time-folders-no-feature-3.md)
- [Urgency (ADR 0098, slice D10)](docs/urgency-adr-0098-slice-d10.md)
- [The conversation's attached tools (ADR 0066, slice S2)](docs/the-conversations-attached-tools-adr-006.md)
- [Groups the host defines](docs/groups-the-host-defines.md), [more](docs/groups-the-host-defines-2.md)
- [Access tier (`access-tier/v1`, feature `sessions`)](docs/access-tier-access-tierv1-feature-sessio.md)
- [The `general` subagent (ADR 0115)](docs/the-general-subagent-adr-0115.md)
- [The window and the answer, Errors](docs/the-window-and-the-answer.md), [more](docs/the-window-and-the-answer-2.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md).
