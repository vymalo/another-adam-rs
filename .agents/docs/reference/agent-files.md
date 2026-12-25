# Agent files: the decisions to keep

For people: [Agent files and `#[tool]`](../../../docs/reference/agent-files.md). This page holds the owner's decisions
the format rests on. A change to the folder format, its validation or `#[tool]` is checked against them; changing one
is an ADR.

## Decisions (accepted by the owner, 2026-09-29)

The owner accepted D1 to D6 as recommended, and added one rule: **keep the structure of eve.dev, GitHub
Copilot and Claude Code for agents and subagents.** The layout is eve's; the file format is the Claude
Code / Copilot custom agent; `.agent.md` is accepted and the name is the stem without `.agent`; unknown
Claude or Copilot keys are accepted with a warning.

| | Decision | Rejected alternative |
|---|---|---|
| D1 | Configuration is YAML frontmatter, not `agent.toml`: one schema shared with Claude Code, Copilot, OpenCode and Agent Skills | TOML: Rust-native, but no agent convention |
| D2 | Tools live in `src/` with an explicit `tools![]`, not `agent/tools/*.rs` auto-discovery | included files are invisible to `cargo fmt` |
| D3 | A subagent that omits `tools:` gets none | inherit all: Claude-compatible, surprising for a durable backend |
| D4 | Unknown frontmatter keys and Agent Skills violations warn (`.strict()` opts in to errors); a missing `description` always fails | fail the build on any |
| D5 | One tool per subagent, named after it. *Amended 2026-11-28* (ADR 0089 slice C4): no tool is named after a subagent; every agent with subagents gets the six session tools, and the one-shot call is `subagent_start` with `mode: one_shot`, `wait: true`; a `tools:` that names a subagent is refused at load (`names_a_subagent`, `crates/adam-agent-fs/src/source.rs`) | a single `delegate { agent, message }` tool |
| D6 | The `dev` feature ships in the facade and is off by default | on by default |
| D7 | *2026-12-10, [ADR 0115](https://github.com/vymalo/another-adam-rs/blob/main/docs/reference/agent-files/general-subagent.md):* the root of a folder that declares no subagent has one, `general`, a copy of itself, made by the assembly (`session_targets` and `Walk::general`, `crates/adam-assembly/src/def.rs`) and never read from a file or written into the manifest, so the digest is unchanged. A folder that declares subagents has exactly those | a `general.md` the loader writes, or a manifest the digest covers |

Also confirmed: adam-rs domain types are **closed enums** (no `#[non_exhaustive]` unless an existing
type already sets the pattern).

## `plugins:`: what to check

The key is read (`crates/adam-agent-fs/src/load/agent.rs`, `check_plugins`: a name of `a-z`, `0-9`, `-`,
`_` and at most 64 characters, no duplicates, scalar options only, and no option name that looks like a
secret) and bound by the assembly (`AgentDef::plugin` / `plugin_with`,
`crates/adam-assembly/src/def.rs`; a name nobody registered is `Error::UnknownPlugin`, exit 78 in a
binary). A subagent's plugins are its parent's and then its own (ADR 0050 decision 8), and `hooks:` stays
an ignored key: an agent file never names a program.

**Check before documenting a `plugins:` example:** does the binary you are writing about register the
name? The `coder` profile registers `audit` and nothing else (*verified 2026-12-13*: `AgentDef::plugin` in
`CoderAgent::try_from_def_with_hooks`, `crates/adam-coder/src/agent.rs`; the sink is `crates/adam-coder/src/audit.rs`).
The `chat` profile of `adam-agent` registers none (no `Plugin`, `HookSet` or `.plugin(` in `bin/adam-agent`), so a
folder it serves exits 78 on any entry. When a binary registers another name, this page, `docs/reference/agent-files.md`, `docs/how-to/write-an-agent.md`, the
`adam-agent-folder` skill and the parity table (row 28) all change together.

## `compaction`: what to check

For people: [the `compaction` subagent](../../../docs/reference/agent-files/compaction.md). ADR 0039 decision 5.

* **One place takes it out of the subagents.** `Loader::take_compaction` (`crates/adam-agent-fs/src/source.rs`) moves it to
  `AgentManifest::compaction`, so the roster, the session tools, `mcp.json` binding and `general` never see it. Its
  keys are checked in `check_compaction` (`crates/adam-agent-fs/src/load/agent.rs`), from the frontmatter's JSON, so a
  new key is covered without a change there.
* **The digest.** The field is left out of the JSON when absent: a folder without one keeps its digest.
* **The vars.** `render_prompt` (`crates/adam-assembly/src/def.rs`) reads it as one more file of the agent, so a var
  that only the summary prompt uses is a used var.
* **The request.** `LlmAgent::compact_if_due` (`crates/adam-llm-agent/src/agent/compacting.rs`) appends it where
  `COMPACTION_TURN` went. Nothing else of the request may change: `an_agents_own_compaction_prompt_replaces_the_built_in_one`
  (`crates/adam-llm-agent/tests/compaction.rs`) holds the prefix, the system prompt, the tools and the model.
* **A test that looks for `COMPACTION_TURN`** to find a summary request does not find one of such an agent: look for
  `tool_choice: none`.

## `general`: what to check

* **Lean first request.** For a root whose only helper is `general` (and not `tools_loading: eager`) `Walk::agent` makes the six tools a
  lazy group, `helpers` (`HELPERS_GROUP`, `crates/adam-assembly/src/def.rs`): a provisional `SessionTools` names and describes them for
  `Groups::bind`, the real ones are made at `Assembly::model`, the guide is the group's note (said by the load), and the copy has
  neither the loader nor the source. Cost in the first request: 448 B (about 112 tokens) for `load__group__helpers`, in
  `bin/adam-agent/tests/fixtures/tool-tokens.txt`; loaded, the six tools are about 9.8 KB (2,450 tokens) and the guide about 3 KB.

The owner's decision of 2026-12-10 is ADR 0115. Evidence, as of the change that made it:

* **One place makes the target.** `session_targets` (`crates/adam-assembly/src/def.rs`) returns `general` for a root whose
  manifest has no subagent (`general_target`); `AgentDef::session_bounds`, `session_defaults`, `child_sessions` and
  `session_starters`, the session tools of `Assembly::model` and the card read it, so they cannot disagree. A helper
  (`is_root` false) gets none. `bounds::local_child` reads the root's own file for its limits and `models:`.
* **One place makes the node.** `Walk::general` clones the root's node: the same `DynTool`s (so an MCP server is the root's
  connection, never a second one), prompt, skills catalog, plugins, retry policies and sources; it drops the tail, the
  session roster and rounds, the outcome observer, and the tools and source of the self-improvement memory
  (ADR 0081 decision 6). Everything a deployment gives every agent (hooks, sources, state, `AccessTierSource`) is
  given when the assembly builds the node.
* **The model pick.** `SessionTools::as_copies` (`crates/adam-llm-agent/src/sessions.rs`): a round of the
  copy carries the parent's `vymalo.model` unless the session's `config` names one.
* **What a child never inherits.** `PROTECTED_CONTEXT_KEYS` (`crates/adam-llm-agent/src/conversation/mod.rs`) is the
  list a child run starts with: the tier, the mode, the caller, the reasoning effort, the language and the unattended flag.
  The thread-tools grant and the uploads are not in it (a test in `crates/adam-ui/src/thread_tools.rs` holds that), so
  a copy has no `turn_output`, `ask_agent`, relayed server or upload request.
* **Asking.** `Conversation::may_ask_person`: a round of the copy carries `CANNOT_ASK_CONTEXT_KEY` (protected, written by
  `round_message` for `SessionTools::as_copies`) and never asks, whatever its mode; the call is refused at once with `NOT_ASKABLE` or
  `NOT_APPROVABLE`. A declared helper asks in an `open`, shown session, or through the run that waits for it ([wait](../../../docs/reference/child-runs/wait.md#who-may-ask-the-person)). The proofs are
  `crates/adam-engine/tests/general.rs` (one-shot, sealed and open copies, and `questions`: each ends, none parks). The round of a
  copy is bound by `limits.max_minutes` (30 minutes by default; `start_round(.., within)`), so a child cannot hold its parent beyond it.
* **A name clash.** A tool, skill, server group or agent called `general` loads (`crates/adam-assembly/tests/general.rs`).
  A tool called like a session tool is refused (`Error::SubagentToolClash`) in a folder with no subagent too: that is the
  one folder that loaded before and does not now.
* **A parked run.** The run keeps the tool array it fixed at its first model call (`state.fixed_tools`,
  `crates/adam-llm-agent/src/agent/model_turn.rs`), so a run parked before the upgrade resumes with the tools it had, and
  the next run has the session tools.
