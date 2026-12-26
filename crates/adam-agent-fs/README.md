# adam-agent-fs

Parse and validate agent directories. An agent is a directory of Markdown and JSON (`agent/instructions.md`,
`skills/`, `subagents/`, `mcp.json`, `schedules/`, `commands/`). This crate reads it into an owned
`AgentManifest` and reports every mistake as a `Diagnostic` with file and line. Layout and formats:
[`agent-files.md`](../../docs/reference/agent-files.md).

It is the files half of the authoring layer, and a leaf: `serde`, `serde_json`
[`serde-saphyr`](https://crates.io/crates/serde-saphyr) (YAML 1.2), `sha2`, `url`, `thiserror`,
[`adam-error`](../adam-error/README.md). No async, no adam runtime crate; it never expands `${VAR}` or reads a
secret. [`adam-assembly`](../adam-assembly/README.md) binds the result.

`ManifestSource` is the seam between where files are and what they mean. `Dir` reads a directory;
`EmbeddedPackage` (what `build.rs` generates) is the second implementation. Both give an equal `Package` and
equal digests for the same files (the tests assert it). Reading at run time is `Dir::new(root).load()`.

**`subagents/compaction.md`** is no subagent: it is `AgentManifest::compaction`, the prompt an agent's history is
summarised with ([its page](../../docs/reference/agent-files/compaction.md), `tests/compaction.rs`).

**`urgency:`** (ADR 0098) is `interactive`, `deferred` or `bulk`, any case. The loader refuses another word on
the key's line and warns that a remote subagent ignores it. The assembly never defers a person's turn. A literal
`AgentFrontmatter` needs `urgency: None` or `..Default::default()`.

**`current_date:`** is `true` or `false`. Absent, a subagent takes its parent's and the root names no date
([built-ins](../adam-llm-agent/docs/built-ins.md)). A folder without the key keeps its digest.

Embedding at build time: [the build script](docs/build-script.md), [the generated file](docs/generated-file.md).
