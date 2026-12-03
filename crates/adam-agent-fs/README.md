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

## API at a glance

| Item | What |
|---|---|
| `ManifestSource` (trait), `Dir` | `load() -> Result<Report, Error>` and `read_resource(&Skill, name) -> Result<Cow<'static, [u8]>, Error>` (the bytes of a file a skill bundles; it refuses a name the skill does not list, so `..` cannot leave its directory). `Dir::new(root)` reads `root/agent/` (one agent) or `root/agents/<name>/` (several); `.optional()` accepts neither, `.default_name(n)` names a root agent whose frontmatter has no `name` (a build script passes `CARGO_PKG_NAME`) |
| `Report`, `Package`, `Layout` | `report.package.agents`, `report.diagnostics`, `errors()`, `warnings()`, `is_ok()`, `into_package(Strictness)` |
| `Diagnostic`, `Severity` | `{ severity: Error \| Warning, path, line: Option<u32>, message }`; `Display` is `path:line: severity: message` |
| `Strictness` | `Lenient` (only errors fail) or `Strict` (warnings fail too) |
| `AgentManifest` | `name`, `path`, `frontmatter`, `instructions` (`body`, `parts`, `prompt()`), `skills`, `subagents`, `mcp`, `schedules`, `commands`. **Breaking:** `commands` is a new public field (a struct literal needs it); it is left out of the manifest's JSON when empty, so a folder without `commands/` keeps its digest |
| `Subagent` | `Local(Box<AgentManifest>)` or `Remote(RemoteAgent)` (`a2a:` URL, `RemoteAuth::Bearer { env }`, `files`: the frontmatter's `files: true`, the file parts of its answer shared as files of the calling run; `session`: the frontmatter's `session:`). **Breaking:** `RemoteAgent` and `EmbeddedRemote` gained the field `files: bool` (a struct literal needs it); it is left out of a manifest's JSON when `false`, so a folder that does not use it keeps its digest. **Breaking:** both gained `session: Option<SessionDef>` too (ADR 0089 slice C3), left out of the JSON when `None` |
| `SessionDef`, `SessionModeDef` | `session:` in a subagent's file ([ADR 0089](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md) slice C3): `mode` (`one_shot`, `sealed`, `open`), the mode a `subagent_start` naming none gets and the widest one may name, and `wait`, a default. Both optional; **an unknown key or word stops the file** (`invalid frontmatter`, with its line; exit 78 in the binaries), since a misspelt one would leave the subagent wider than written; on a root agent the block is a warning and ignored. `SessionModeDef` is the file's closed word for `adam_runtime::SessionMode`, which `adam-assembly` maps with no wildcard. `AgentFrontmatter::session` is left out of the JSON (and the digest) when absent |
| `OutputDef`, `OutputModeDef` | `limits.output` in the root agent's file ([ADR 0090](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0090-a-tool-result-is-bounded-when-it-is-made-and-a-command-that-succeeds-says-so.md) slice T3): the default `output` of each command tool, `run_checks`, `run` and `run_command`, each `Option<OutputModeDef>` (`on_error`, `full`); a tool left out keeps its own default and a call's `output` wins. **An unknown key or word stops the file** (`invalid frontmatter`, with its line; exit 78 in the binaries); on a subagent the block is a warning and ignored. `OutputModeDef` is the file's closed word for `adam_code_tools::OutputMode`, which `adam-coder` maps with no wildcard; `adam-agent` has no command tools and reads nothing of it. **Breaking:** `Limits` gained `output: Option<OutputDef>`, so a struct literal built field by field needs it; it is left out of the JSON (and the digest) when absent |
| `Skill`, `SkillLayout`, `SKILL_RESOURCE_LIMIT` | `name`, `description`, `license`, `compatibility`, `metadata`, `allowed_tools`, `body`, `resources` (paths, not contents; `SKILL_RESOURCE_LIMIT` is the 1 MiB one skill may bundle) |
| `Schedule` | `name` (`a/b` from the path), `cron` (empty unless the schedule repeats), `at`, `after`, `timezone`, `agent`, `prompt`; `when()` parses the one of the three it has. **Breaking:** `at` and `after` are new public fields, and so on `EmbeddedSchedule` (a struct literal needs them); they and an empty `cron` are left out of the JSON, so a `cron` schedule keeps its digest |
| `When`, `Cron`, `At`, `parse_at`, `parse_after`, `time_zone`, `WhenError`, `AFTER_MAX` | the three forms of a schedule (ADR 0060): `Cron::parse` (five fields, the Vixie day rule, `is_time_of_day`), `parse_at` (an instant or a civil time, stricter than jiff's parser), `parse_after` (`1h30m`, at most 366 days), `time_zone` (a zone by name from jiff's bundled database, never the host's: the dependency on jiff enables `tzdb-bundle-always`). Nothing here reads a clock. `adam-schedule` evaluates these; it reads `When` from here rather than defining its own |
| `Command`, `MAX_COMMANDS`, `COMMAND_DESCRIPTION_MAX`, `COMMAND_HINT_MAX`, `COMMAND_TEMPLATE_MAX` | `commands/<name>.md` (root agents only): `name` (the agent-name rule), `description` (at most 200 characters), `argument_hint`, `template` (the body: `$ARGUMENTS`, `$1` to `$9`), `path`. At most 50 per agent, a template at most 32 KiB; the shell form `` !`...` `` is refused. The agent serves them (`adam-a2a-runtime`'s `Commands`). The name is the file name minus one `.md`; a file of `commands/` is a regular file of at most 40 KiB (`foo.md.md`, a FIFO, a larger file and a duplicate name are errors; a file that is not `*.md` is skipped with a warning) |
| `Mode`, `MAX_MODES`, `MODE_TITLE_MAX`, `MODE_DESCRIPTION_MAX` | `modes/<name>.md` (root agents only, ADR 0039 decision 3): `name` (the file stem, the agent-name rule), `title` (at most 60 characters, default the name), `description` (required, at most 200), `tools` (`Option<ToolList>`: the allowlist of the tools the model is shown while the mode is in force; absent, the agent's own), `default` (exactly one mode of a folder says `true`), `prompt` (the body, added to the agent's instructions) and `path`. At most 16 per agent, a file at most 40 KiB; `permission:` is refused until the rules of ADR 0039 decision 4 are built. **Breaking:** `AgentManifest::modes` and `EmbeddedAgent::modes` are new public fields (a struct literal needs them); both are left out of the JSON when empty, so a folder without `modes/` keeps its digest. `EmbeddedMode` holds a mode's embedded text, parsed by the one parser |
| `ReferenceDef`, `check_references`, `parse_references_file`, `read_references_leniently`, `is_reference_name`, `MAX_REFERENCES` | the repositories an agent reads and never writes (`references:` in the root's frontmatter, the deployment's `ADAM_REFERENCES_FILE`, a repository's `.agents/references.json`): one shape and one set of checks (name, one-line description of at most 200 characters, an address with no credentials, query string or fragment, a branch; at most 16, a name once). `read_references_leniently` keeps the valid entries of a file somebody else wrote and says why it left the others out. `AgentFrontmatter::references` is left out of the JSON and the digest when empty |
| `AgentFrontmatter`, `Limits`, `Card`, `ExtendedCard`, `ToolList`, `ModelRef`, `SkillSelection`, `ToolsLoading` | the shared agent and subagent schema; unknown keys are kept in `extra`. **Breaking:** `reasoning_effort` (the level the agent's model calls ask for by default, ADR 0063) and `model_preset` (the named preset they start from, ADR 0064) and `model_fallback` (the alias the run continues on, once, when the endpoint refuses its model as locked; overrides the preset's and the profile's `fallback`; local only, warned on a remote subagent; ADR 0064 amended 2026-11-23) are new public fields, so a struct literal needs them (or `..Default::default()`); both are left out of the JSON when absent, so a folder that does not use them keeps its digest. `tools_loading` (`ToolsLoading`: `eager`, `lazy` or `searchable`, ADR 0066) says how the agent's own tools are offered; it defaults to `lazy` and is left out of the JSON when it is, so a folder that does not set it keeps its digest. The effort is kept as the word written (`none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`): `adam-assembly` parses it against the model's profile, and `effort` (Claude Code's key) stays ignored with a warning. `Card.extended` (`ExtendedCard`: `description`, `skills`) is what an authenticated A2A caller sees on top of the public card. `si_memory` (`SiMemoryKey`: `off`, `on`, or `SiMemoryOptions` with `recall`, `record`, `preload_kib`, `scopes`) is the agent's self-improvement memory (ADR 0081 decision 11): an unknown or secret-looking option is a load **error**, not a warning, and the key is not Claude Code's ignored `memory:` |
| `SkillFrontmatter`, `ScheduleFrontmatter`, `CommandFrontmatter` | the other YAML schemas. **Breaking:** `ScheduleFrontmatter` gains `at` and `after` (a struct literal needs them) |
| `McpSettings` | the keys of an `mcp.json` entry that change how a server is used: `timeout_secs` (`timeoutSecs`), `connect_timeout_secs` (`connectTimeoutSecs`), `instructions` and `prompts` (`false` turns them off) and `parallel` (`false`: the server's calls run alone in their turn, ADR 0049; **a new field of `McpSettings`, which breaks struct literals**); `McpServer::settings()`. Seconds are whole numbers from 1, refused otherwise when the file is loaded; the deployment caps them (`adam-mcp`). Left out of a manifest's JSON when every key is as it is without them, so a folder that does not use them keeps its digest (`digest_unchanged_without_keys`). **Breaking:** both variants of `McpServer` gained the field `settings: McpSettings`, so a literal or a struct pattern without `..` needs it |
| `McpConfig`, `McpServer`, `McpWhen`, `RemoteKind`, `EnvRef` | `mcp.json`; `when` (an adam extension) is `{ keywords }` — the server is one group of tools (ADR 0066), withheld until the run's task mentions one of the keywords or the run calls `load__group__<server>` (`McpServer::when()`, `MAX_WHEN_KEYWORDS` 16, `MAX_WHEN_KEYWORD_CHARS` 64; no control or format character; the server's name must be a group name — `group_name_fits`, `MAX_GROUP_NAME_CHARS` 40 — because it becomes the group's name; `paths` is not supported and is ignored with a warning); a `when` is left out of the manifest's JSON when absent, so a folder that does not use it keeps its digest; `env_references()` lists the `${VAR}` names, never values; `merged_with(extra)` adds the servers of another config and refuses a name both have (it returns the clashing names, nothing merged); `McpServer::is_optional()` is `optional: true` (a server that may be missing at startup; `McpServer`'s variants gained the field `optional`, so a struct pattern without `..` or a literal breaks); `McpServer::shares_files()` is `files: true` (the images, audio and blobs of its results are shared as files of the run, see `adam-mcp`). **Breaking:** both variants gained the field `files: bool`, so a literal or a struct pattern without `..` needs it; both also gained `when: Option<McpWhen>`, so a literal or a struct pattern without `..` needs it too |
| `split_env_references(text)`, `Segment` | the one grammar of `${VAR}` / `${VAR:-default}`: a text cut into `Literal` and `Ref(EnvRef)` segments (a `${` that is not a reference stays in the literal text). `env_references()` is built on it, and so is the run-time expansion of `adam-mcp`; a property test checks that it agrees with the scanner it replaced and that the segments write back to the text. `EnvRef::written()` is the reference as written |
| `split(text)` | the frontmatter splitter: `Split { frontmatter, body, .. }` or `SplitError::Unterminated` |
| `parse_skill`, `parse_mcp` | the pure text-to-value parsers, for callers that hold text and not a directory |
| `is_agent_name`, `is_skill_name`, `is_tool_name`, `is_env_name` | the name patterns |
| `is_format_or_control(c)` | whether `c` is a control (Cc) or format (Cf) character: what a page, a card or a prompt may not show. Re-exported by `adam-a2a-runtime` and `adam-ui`; it lives here because `adam-mcp` needs it without the A2A SDK |
| `Error` | `Io { path, source }` (the source could not be read), `Invalid { diagnostics }` (`into_package` refused) and `Codec { action, what, source }` (a manifest could not be encoded or decoded); implements `adam_error::Classify` (`NotFound`, `Internal`, `Invalid`) |
| `Digest`, `digest_with`, `Dir::digest` | `sha256:...` of a normalised manifest and its skill resources: the same for a directory and for the embedded copy of it |
| `EmbeddedPackage`, `EmbeddedAgent`, `EmbeddedSkill`, `EmbeddedSubagent`, `EmbeddedCommand`, ... | the `'static` form of a package, built by generated code (**breaking:** `EmbeddedAgent` gained the field `commands`; generated code is rewritten by the build, a hand-written literal needs it); `EmbeddedPackage` is a `ManifestSource`, `EmbeddedAgent::{to_manifest, frontmatter, recompute_digest, verify, resource}` |
| `build(dir)`, `Build`, `BuildError`, `Emitted`, `Generated` (feature `build`) | the code generator for `build.rs` |

```rust
use adam_agent_fs::{Dir, ManifestSource, Strictness};

let report = Dir::new(env!("CARGO_MANIFEST_DIR")).default_name(env!("CARGO_PKG_NAME")).load()?;
for finding in &report.diagnostics {
    eprintln!("{finding}"); // agent/skills/pdf/SKILL.md:2: warning: `name: pdf-tools` does not match ...
}
let package = report.into_package(Strictness::Lenient)?; // Err when there is an error
```

A problem in the files is a diagnostic, not an `Err`: one load reports every mistake. An item
with an error is left out of the package (a skill without a description, a subagent that does not
parse), so a package next to errors is what *could* be read, not something to run.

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

## What is checked

| File | Errors (the item is skipped or the build fails) | Warnings (kept) |
|---|---|---|
| directory | `agent/` and `agents/` together; neither (unless `.optional()`); no `instructions.md`; `agents/<name>` whose `name:` differs; two subagents or skills with one name; an empty prompt; a file that is not UTF-8 | an entry that is not part of an agent directory (`tools/`, ...); `agents/<x>` without `instructions.md`; `schedules/` or `commands/` in a subagent; a directory inside `commands/` |
| frontmatter | a `---` first line with no closing `---`; YAML that does not parse (line reported); `api_key`, `apiKey`, `token`, `secret`, `password`, `base_url` ("secrets and endpoints belong in the environment"); a `model` that is a URL; an invalid `vars` key; an invalid `references` (a name that is not a directory name, no description, credentials in an address, more than 16, a name twice); `a2a` on the root agent, a bad `a2a` URL or `auth`; a subagent with no `description` or no body; `limits.max_minutes` over 1,440; `limits.max_parallel` outside 1 to 32; `limits.max_processes` outside 1 to `MAX_PROCESSES_LIMIT` (256), `limits.command_memory` that is not a size or is under 64 MiB, `limits.command_cpu` that is not a share or is under `100m` (new `Limits` fields `max_processes`, `command_memory`, `command_cpu`: each only lowers the deployment's `MAX_PROCESSES`, `COMMAND_MEMORY_MAX`, `COMMAND_CPU_MAX`, ADR 0065; a `Limits` literal built field by field needs them); `limits.max_output_tokens` of `0` (leave the key out to take the model's profile and the 128,000 fallback, ADR 0064); a `retry` entry with no `attempts`, `attempts` outside 1 to 20, a `backoff` or `max_backoff` that is not a duration (`500ms`, `1s`, `30m`, `1h`) or over `1h`, a `max_backoff` under the `backoff` (default `1s`), a `multiplier` that is not positive, an empty `on` or a class that is not `transient`, `rate-limited` or `conflict`, a name that is not a tool name (`is_retry_tool_name`: `A-Z`, `a-z`, `0-9`, `_`, `-`, at most 64), an unknown key in a `retry` entry; a `session` block with a key other than `mode` and `wait`, a `mode` other than `one_shot`, `sealed`, `open`, or a `wait` that is not a boolean; a `limits.output` block with a key other than `run_checks`, `run` and `run_command`, or a value other than `on_error` and `full` | unknown keys; Claude Code and Copilot keys adam ignores (`color`, `permissionMode`, `target`, ...); `mcpServers` / `mcp-servers` (use `mcp.json`); a `name` that is not a valid identifier (the file name is used, lower-cased when needed); tool names adam cannot bind (`Read`); `maxTurns` disagreeing with `limits.max_turns`; `limits.max_minutes` on an agent that is not a subagent; `references` on a subagent; a prompt over Copilot's 30,000 characters; `files` on a file that is not a remote subagent (it is for `a2a`; an MCP server takes it in `mcp.json`); `retry` on a remote subagent; `session` on an agent that is not a subagent; `limits.output` on a subagent (the command tools are the process's) |
| `SKILL.md` | no `description`; unparseable YAML or an unterminated frontmatter | `name` different from the directory, missing, or breaking the name rule; a description over 1024 or `compatibility` over 500 characters; a flat skill without frontmatter (its first line becomes the description) |
| `mcp.json` | invalid JSON; a `url` without `type`; an unsupported `type`; `command` and `url` together; a key such as `apiKey`; a server named `load` (reserved for the group loaders); a `when` server whose name is not a group name (lowercase letters and digits, single underscores, at most 40); a server or allow-listed tool name that cannot become `<server>__<tool>` within 64 characters (a server name has no `__` and does not end in `_`, a tool name does not start with `_`, so that `a` + `_x` and `a_` + `x` are never both `a___x`) | unknown keys; a header, environment value or URL that carries a literal credential (`Bearer sk-...`, `X-Api-Key: ...`, `user:pw@`); a `${` that is not a reference |
| schedule | none or more than one of `cron`, `at`, `after`; a `cron` that does not parse or never fires; an `at` that is not a time or names no real date; an `after` that is not a duration, zero or over 366 days; a time zone the bundled database does not have; no body; `agent:` naming another agent | unknown keys; a `timezone` that `after`, or an `at` with its offset, ignores |
| command | no `description`, one over 200 characters, an `argument-hint` over 100, a name that breaks the agent-name rule, no body, a template over 32 KiB, a template with the shell form `` !`...` ``, more than 50 commands | unknown keys |
| mode | no `description`, one over 200 characters, a `title` over 60, a name that breaks the agent-name rule, a `permission:` (refused, not ignored), a folder whose modes do not say `default: true` exactly once, more than 16 modes, a duplicate name, a file over 40 KiB, a directory or a file that is not `*.md` | unknown keys; `modes/` in a subagent (ignored: modes belong to the root agent) |

The Agent Skills rules follow the spec's client guide (lenient: a name mismatch or an over-long
field warns; a missing description or bad YAML skips the skill). Skipping is an *error* here
because these files are our own source, not a third-party install.

Formats accepted unchanged: a Claude Code agent (`.claude/agents/x.md`) and a GitHub Copilot
custom agent (`.github/agents/x.agent.md`) read as subagents when copied into `subagents/`. The
`.agent.md` suffix is dropped from the name. Claude's `maxTurns` is read as
`limits.max_turns`; `limits.max_minutes` (the time limit of a subagent's run, in minutes: 30 when absent, `0` none, `MAX_MINUTES_LIMIT` 1,440 at most; a new field of `Limits`, which breaks struct literals); `limits.max_output_tokens` (at least 1; absent, the assembly resolves the agent's cap from its preset, the model's profile and 128,000, ADR 0064); `limits.max_parallel` (the tool calls of one turn that run at once, 1 to `MAX_PARALLEL_LIMIT` = 32, an error outside it; it only lowers the deployment's `MAX_PARALLEL_TOOL_CALLS`; **a new field of `Limits`, which breaks struct literals**); `tools` is a list or a comma-separated string. `retry` (ADR 0061) is a map from a tool's name to a `RetryDef`
(`attempts`, `backoff`, `max_backoff`/`maxBackoff`/`max-backoff`, `multiplier`, `on` as a list or one
comma-separated string; a duration written as a bare number is kept as text for the loader to refuse), with `RetryDef::initial_backoff`, `bound`
and `factor`, `retry_duration`, `MAX_RETRY_ATTEMPTS` (20), `MAX_RETRY_BACKOFF` (1 h), `DEFAULT_RETRY_BACKOFF` and
`DEFAULT_RETRY_MAX_BACKOFF` (the runtime's defaults) and `RETRY_CLASS_NAMES`; **a new field of
`AgentFrontmatter`**, left out of the JSON and the digest when empty.

## Tests

`cargo test -p adam-agent-fs` (add `--features build` for the code generator; `--all-features` in CI):

* `tests/rules.rs`: one directory per rule (137), each producing exactly one diagnostic of
  the stated severity; the valid fixture (`tests/fixtures/valid`) with none; ordering, ignore
  rules, symbolic links, non-UTF-8 files; `optional` and `files` in `mcp.json` are booleans that
  default to `false` (a string refuses the file); `files: true` on a remote subagent is read, and absent
  is `false`; `session:` is read on a local and a remote subagent and absent by default, a bad one stops
  the file with its line (`session_on_a_subagent_is_read_local_and_remote_and_absent_by_default`,
  `a_bad_session_block_stops_the_subagent_with_its_line`). The valid fixture's remote `billing` files
  `session: { mode: sealed, wait: true }`, so the golden and the trybuild test cover its generated literal.
* `tests/conformance.rs`: all 75 vendored `.agents/skills/*/SKILL.md` of this repository parse
  with no error and no warning; a Claude Code agent and two Copilot agents
  (`tests/fixtures/{claude,copilot}-agents`) parse unchanged as subagents.
* `tests/modes.rs`: a mode's title, description, `tools:` and prompt are read, and the `tools:`
  spellings an agent file takes; a missing description, a bad name, a `title` or `description` over
  its cap, more than 16 modes and a duplicate name are refused; exactly one mode says `default: true`;
  a `permission:` is refused rather than ignored; a subagent's `modes/` and anything that is not a
  flat `*.md` are warnings; a folder without `modes/` keeps its digest; each agent of a package has
  its own modes.
* `tests/splitter.rs` (proptest): the splitter and the parsers never panic on arbitrary text; an
  unclosed `---` is always an error; the split loses no byte.
* Unit tests next to the code: the splitter, name patterns, `${VAR}` scanning, and `when.rs` (cron fields and the day rule, `at`, `after`).
* `tests/codegen.rs` (feature `build`): a golden test of the generated source
  (`tests/golden/adam_agent.rs.golden`, the absolute root written as `{ROOT}`; regenerate with
  `ADAM_UPDATE_GOLDEN=1`); an invalid directory fails with `path:line` diagnostics and writes
  nothing; warnings versus `.strict()`; `rerun-if-changed` equals the set of every file and
  directory; a missing directory with and without `.optional()`; a layout that is not the one asked
  for; the 1 MiB resource cap; the output is written only when it changed.
* `tests/compile.rs` (feature `build`): a trybuild **pass** test. It generates the source for the
  valid fixture, a multi-agent package and an absent one, appends a `main`, and has trybuild compile
  and run each under `deny(warnings, missing_docs, unreachable_pub)`. The `main` asserts that the
  embedded package equals what `Dir` reads from the same files, that the digests agree and that
  `verify()` holds. Skipped under `cargo-llvm-cov`.
* [`adam-agent-fixture`](../adam-agent-fixture/README.md): a crate with a real `build.rs` and
  `adam::include_agent!()` over the same valid fixture; its tests are the end-to-end version of the
  same equality.
* Unit tests next to the code: the digest (framing, resources), the embedded types (conversion,
  damaged JSON, `verify`), the literal escaping of the generator, and the serde round trip of the
  frontmatter.

New in slice 4 ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md)): `limits.max_open_sessions` (1 to `MAX_OPEN_SESSIONS_LIMIT` = 100), `max_working_sessions` (1 to `MAX_WORKING_SESSIONS_LIMIT` = 32, at most the open one when both are given) and `max_session_rounds` (`MAX_SESSION_ROUNDS_LIMIT` = 2 to 200), with camelCase aliases: errors outside the range, a warning on a subagent (the keys are the root's). They only lower the deployment's `SESSION_*`. **Breaking:** three new fields of `Limits`, so struct literals stop compiling.

`plugins:` (ADR 0050, slice H6a): `AgentFrontmatter::plugins`, a list of `PluginRef` (a bare name, or `{name, options}` of scalars). The loader checks the shape: a name that is not an agent name, a name twice and an option that looks like a secret (a secret-sounding key with a literal value, or a `Bearer`/`sk-`/`ghp_` value) are errors; `${VAR}` is not a secret. Left out of the JSON and the digest when empty. Test: `plugins_are_read_bare_or_with_options_and_a_secret_option_is_refused`.
