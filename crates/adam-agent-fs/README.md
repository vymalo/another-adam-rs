# adam-agent-fs

Parse and validate agent directories. An agent is a directory of Markdown and JSON
(`agent/instructions.md`, `skills/`, `subagents/`, `mcp.json`, `schedules/`, `commands/`); this crate reads
it into an owned `AgentManifest` and reports every mistake as a `Diagnostic` with the file and
the line. The layout, the file formats and the reasons are in
[`docs/reference/agent-files.md`](../../docs/reference/agent-files.md).

## Where it sits

The **files half of the authoring layer** (slices S4 and S5). It is a leaf: `serde`, `serde_json`,
[`serde-saphyr`](https://crates.io/crates/serde-saphyr) (YAML 1.2, deserialize only), `sha2`, `url`,
`thiserror` and [`adam-error`](../adam-error/README.md). No async, no `tokio`, no adam runtime
crate, and it never expands `${VAR}` or reads a secret. The binding to `LlmAgent` ([`adam-assembly`](../adam-assembly/README.md), S6)
builds on it; the MCP client (S11) is not here yet.

`ManifestSource` is the seam between where the files are and what they mean. `Dir` reads a
directory; `EmbeddedPackage` (the static manifest `build.rs` generates, see
[Embedding at build time](#embedding-at-build-time)) is the second implementation, and a remote one
can sit next to them.
Its signature has only manifest types and diagnostics: no `walkdir`, `notify` or `std::fs` type.
Directory walking uses `std::fs`, so there is no `walkdir` dependency either.

## The `urgency:` key (ADR 0098, slice D10)

`AgentFrontmatter::urgency` is the word of `urgency:` as written (`interactive`, `deferred` or `bulk`, any letter case): how long
the agent's model calls may wait when nobody waits for the run (a firing of a schedule). The loader refuses another word with an
error on the key's line, and warns that a remote subagent ignores it; the assembly turns it into a setting that **never defers a
person's turn**. `adam-model` is a dev-dependency only: a test keeps the loader's words equal to `Urgency::ALL`. The struct gains a
public field, so a literal of it needs `urgency: None` or `..Default::default()`.

## Embedding at build time

Feature `build` (off by default; a crate lists it under `[build-dependencies]`) adds the code
generator. A whole build script:

```rust
// build.rs
fn main() -> Result<(), adam_agent_fs::BuildError> {
    adam_agent_fs::build("agent").emit()?; // "agents" for agents/<name>/
    Ok(())
}
```

```rust
// src/main.rs (or lib.rs); the crate depends on `adam`, which re-exports this crate as `adam::agent_fs`
adam::include_agent!();          // AGENTS, AGENT (an `agent/` package) and PACKAGE

let root = AGENT.to_manifest()?; // the owned AgentManifest, when you want to walk it
println!("{} {}", AGENT.name, AGENT.digest);
```

`emit()` reads `CARGO_MANIFEST_DIR`, `CARGO_PKG_NAME` and `OUT_DIR`, loads the directory with
[`Dir`](src/source.rs) (the parser and the validator of the run-time path), and prints cargo
directives:

| Directive | When |
|---|---|
| `cargo::rerun-if-changed=PATH` | the agent directory and every file and directory in it (so a new file rebuilds, and so does an ignored file that is renamed into place). Nothing when the directory does not exist: a missing path would make the script rerun on every build |
| `cargo::error=path:line: message` | every error; with `.strict()` every warning too. `path` is relative to the package root, so editors and CI link it. The build fails, and `emit()` returns `Err` |
| `cargo::warning=path:line: message` | every warning |

*Verified 2026-09-29* with cargo 1.94.1 (a scratch build script): `cargo::error=` and `cargo::warning=`
lines show as `error: pkg@version: text` and `warning: ...`, and a script that logged an error fails
the build (`error: build script logged errors`) even if it exits 0; a `rerun-if-changed` path that
does not exist makes the package dirty on every build (`the file ... is missing`); and creating a file
in a watched directory makes the package dirty. `cargo::error` needs cargo 1.84 or newer.

It writes `OUT_DIR/adam_agent.rs` (the source `include_agent!` includes) and
`OUT_DIR/adam_manifest.json` (the normalised manifest and the digest of each agent, for people and
tools), each only when the bytes changed, so an unchanged agent does not rebuild the crate.

Options: `.optional()` (no `agent/` is fine: `AGENTS` is empty), `.strict()` (warnings fail the
build), `.name(n)` (the root agent's name when its frontmatter has none; default `CARGO_PKG_NAME`),
`.crate_path(p)` (how the generated code names this crate; default `::adam::agent_fs`, use
`::adam_agent_fs` when the crate depends on this one directly), and `.root(dir)` / `.out_dir(dir)`
(default `CARGO_MANIFEST_DIR` / `OUT_DIR`; tests set them). `.emit_to(&mut writer)` sends the
directives to a writer, and `.generate()` returns the source, the manifest JSON, the findings and the
watch list without printing or writing anything. `BuildError`'s `Debug` prints its message, so
`fn main() -> Result<(), BuildError>` gives cargo one readable line.

What is in the generated file:

* Prompts, skill bodies, schedule prompts, command templates and `instructions/*.md` are raw string literals, already
  normalised (frontmatter removed, LF endings, trimmed): no parsing at startup.
* The frontmatter is JSON, read back by `EmbeddedAgent::frontmatter()` into the same
  `AgentFrontmatter` the directory path uses, so there is no second schema.
* `mcp.json` is `include_str!` of the file (placeholders unexpanded, no secret can be in the build).
* Skill resources are `include_bytes!` of the file, up to 1 MiB per skill (`SKILL_RESOURCE_LIMIT`); over that is a build error. `ManifestSource::read_resource` serves their bytes from either source (`adam-assembly` reads them for `read_skill_file`).
* Every agent, at every depth of subagents, carries its `digest`.

The generated code is plain `'static` data, so it is const-evaluated and costs nothing at startup.
Build script and runtime must use the same version of this crate (they do when both come from the
workspace or from `adam`), because the generated code fills the public fields of the `Embedded*`
types.

```mermaid
sequenceDiagram
  participant C as cargo
  participant B as build.rs
  participant D as Dir source
  participant O as OUT_DIR
  participant R as rustc
  C->>B: run (first build, or a watched path changed)
  B->>D: load agent or agents
  D-->>B: Report with the package and every diagnostic
  B-->>C: cargo::rerun-if-changed for the directory and each file
  B-->>C: cargo::warning and cargo::error with path and line
  alt an error, or a warning under strict
    B-->>C: Err, the build stops before rustc
  else valid
    B->>O: adam_agent.rs and adam_manifest.json, only when changed
    C->>R: compile the crate
    R->>O: include_agent! includes adam_agent.rs
    R->>R: include_bytes! and include_str! read the files
  end
```

```mermaid
stateDiagram-v2
  [*] --> Watching: first build
  Watching --> Loading: a watched path changed, or build.rs changed
  Loading --> Refused: an error, or a warning under strict
  Loading --> Generated: the package is valid
  Refused --> Loading: the file is fixed (its path is still watched)
  Generated --> Watching: adam_agent.rs written only if its bytes changed
```

Reading the same files at run time (the `dev` feature of `adam-assembly`, slice S10, which also reloads them
when they change) is `Dir::new(root).load()`:
both give a `Package`, and the two are equal for the same files, which the tests assert.
`Dir::digest(&manifest)` and `EmbeddedAgent::digest` are equal too.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-agent-fs/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-agent-fs/README.md#api-at-a-glance)
- [What is checked](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-agent-fs/README.md#what-is-checked)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-agent-fs/README.md#tests)
