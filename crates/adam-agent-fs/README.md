# adam-agent-fs

Parse and validate agent directories. An agent is a directory of Markdown and JSON
(`agent/instructions.md`, `skills/`, `subagents/`, `mcp.json`, `schedules/`, `commands/`); this crate reads
it into an owned `AgentManifest` and reports every mistake as a `Diagnostic` with the file and
the line. The layout, the file formats and the reasons are in
[`docs/reference/agent-files.md`](../../docs/reference/agent-files.md).

## Parts

- [Where it sits](docs/where-it-sits.md)
- [The `urgency:` key (ADR 0098, slice D10), Embedding at build time](docs/the-urgency-key-adr-0098-slice-d10.md), [more](docs/the-urgency-key-adr-0098-slice-d10-2.md), [more](docs/the-urgency-key-adr-0098-slice-d10-3.md), [more](docs/the-urgency-key-adr-0098-slice-d10-4.md), [more](docs/the-urgency-key-adr-0098-slice-d10-5.md), [more](docs/the-urgency-key-adr-0098-slice-d10-6.md), [more](docs/the-urgency-key-adr-0098-slice-d10-7.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-agent-fs/README.md).
