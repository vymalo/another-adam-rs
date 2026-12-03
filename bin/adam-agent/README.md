# adam-agent

One binary that serves **any agent folder** over A2A. The agent is files, read when the process starts:
instructions, card, skills, subagents and the MCP servers whose tools it uses. A chat assistant, a
researcher on a web-search server, a reviewer: each is a folder, not a build.

```sh
ADAM_AGENT_DIR=dev/agents/assistant \
DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test \
MODEL_BASE_URL=http://127.0.0.1:8081/v1 MODEL_API_KEY= MODEL=mock-assistant \
A2A_BEARER_TOKENS=dev-token PUBLIC_URL=http://127.0.0.1:8080/ \
  cargo run -p adam-agent
```

Installed with Homebrew (`brew install vymalo/tap/adam-agent`, one binary for Linux (static) and macOS, arm64 and x86_64,
built from each release) it is the same process: `adam-agent --version` (`adam-agent X.Y.Z`, no build revision) and `adam-agent --help` answer before any
configuration is read; every other invocation is configured by its environment alone, and no configuration is exit 78.
A laptop needs the folder, a model endpoint, a bearer token, a `PUBLIC_URL` and `DATABASE_URL=sqlite://<file>` (no
database server): [the quick start](../../README.md#install-adam-agent).

It is the second binary over [`adam-service`](../../crates/adam-service/README.md), the first being
[`adam-coder`](../adam-coder/README.md); the process (the store, the roles, the notifications, the exit
codes) is the same code. What is different is the agent: `adam-coder` has an embedded one and nine tools of its own
written in Rust (a worktree, its files, checks, a pull request); `adam-agent` has **none of its own**, and the
only tools it brings are the person's screen and a plan: `ask_user`, `show`, `ui_catalog`, `plan_work`, `plan_check` and `plan_add`
([`adam-ui`](../../crates/adam-ui/README.md)). Everything else an agent can do comes from its folder.

## The agent folder

`ADAM_AGENT_DIR` is **required by every role** (there is no default and no embedded copy: a silent persona
would hide a missing mount). It names the directory that holds `agent/`, or `agent/` itself, in the format of
[`docs/reference/agent-files.md`](../../docs/reference/agent-files.md). It holds exactly one agent (`agents/` with several is refused),
and it is read once, at startup ([ADR 0004](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0004-agent-folders-at-run-time.md)): an edit
applies at the next start, and a restart is a deploy.

| In the folder | What it does here |
|---|---|
| `agent/instructions.md` frontmatter `name` | the registered name of the agent, which is the key of its stored runs: **renaming strands the runs of the old name**. Required |
| `description` or `card.description` | the A2A card needs one of them (exit 78 for a role that serves A2A otherwise) |
| `card:` | the card: `name`, `skills` (`id`, `name`, `description`, `tags`, `examples`) and `extended` (`description`, `skills`: what an authenticated caller sees on top, `GetExtendedAgentCard`). The URL is `PUBLIC_URL`, the version is this binary's with the build's revision as build metadata (`0.1.0+6478fbc`, `+unknown` without one: the build argument `ADAM_BUILD_REVISION` of the image) |
| `limits:` | `max_turns`, `max_tool_calls`, `max_output_tokens` (the cap this agent asks for; absent, its preset's, the model's profile's, then 128,000, clamped to the model's limit and window, ADR 0064), `max_history_tokens` |
| `model:` | the model alias of the agent, when it should not be `MODEL` |
| `vars:` | `{{placeholders}}` of the prompt. **Every var needs a value in the file**: nothing in this binary supplies one, so a var declared without a value (or one the prompt does not use, or a placeholder `vars` does not declare) stops the process at startup, naming it |
| `tools:` | optional; selects among the tools the agent has (`ask_user`, `show`, `ui_catalog`, `plan_work`, `plan_check`, `plan_add`, the MCP tools `<server>__<tool>`, the skills' tools, the subagents). `linear__*` takes a server's tools. A name that is none of them is refused with a suggestion |
| `tools_loading:` | `eager` puts every tool in every request, as before the key existed, and a server whose `mcp.json` entry has a `when` is offered too (nothing is withheld); `lazy` (the default) starts lean and lets a run load tools in groups (ADR 0066). `searchable` is accepted and behaves as `lazy` until searchable groups land |
| `plugins:` | compiled hooks the **deployment** registered by name (`AgentDef::plugin`; a subagent inherits its parent's, then adds its own). **This binary registers none**, so any entry stops the start (exit 78): [`docs/reference/agent-files.md`](../../docs/reference/agent-files.md#file-formats) |
| the body | the system prompt |
| `skills/` | Agent Skills: a catalog the model loads from on demand (`load_skill`, `read_skill_file`) |
| `subagents/` | assembled and **registered beside the agent** (`<name>/<subagent>`): started with `subagent_start` (no tool is named after a subagent, ADR 0089 slice C4; a `tools:` that names one is exit 78), a child run with its own prompt and tools. A subagent gets only the tools it lists; a tool that asks the person reaches them only from an `open` session a client shows |
| `mcp.json` | MCP servers whose tools the agent gets, see [below](#mcp-servers-from-the-folder). Connected by the **workers** |
| `schedules/` | run ([ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)): the worker roles register the agent's scheduler (`<agent>/adam.schedule`, its own, so agents that share one database never step each other's), and a `schedules` worker component reconciles the scheduler runs with the folder at start (logged as `schedules reconciled`, with what it started, kept and cancelled; a store that is not reachable yet is tried again with a backoff of up to a minute, and a stop ends it at once); a folder with none cancels the schedulers it had. Each firing is a run of the agent with the prompt as a person's message, in a conversation of its own (`adam.schedule:<agent>/<name>@<due>`) that no A2A caller lists. `control-plane` does neither |
| `commands/` | prompt templates (`commands/<name>.md`: `description`, optional `argument-hint`, a body with `$ARGUMENTS` and `$1` to `$9`). The card lists `commands/v1` with them, and a message that names one (in its metadata, or as `/name arguments` at the start of its text) is expanded before it is stored: [`docs/reference/agent-files.md`](../../docs/reference/agent-files.md#commands-commandsnamemd), [`a2a-server.md`](../../docs/reference/a2a-server.md#commands-commandsv1). A folder without `commands/` lists nothing |

The built-in tools are the person's screen ([`adam-ui`](../../crates/adam-ui/README.md)), and the same ones
`adam-coder` has, with descriptions that fit any agent:

* `ask_user { question, title?, description?, choices?, freeInput?, submitLabel? }`: the run parks, A2A reports
  `input-required` with the question, and the person's answer resumes it. With `choices` (up to 8 questions: radio
  buttons, checkboxes, a searchable list, a deck of pictures or a typed answer, options with a label and a
  description) and a screen that can draw a form, the question carries one Choices surface with its title and its
  description of why, and the answers come back as the result (`- db: pg`); otherwise the form is listed in the
  question's text. `asks_user` is `true`; a subagent may have it, and the loop refuses the question in a child
  run nobody can answer (a kept-open session a client shows is the one that may ask).
* `show { blocks, title? }` and `ui_catalog {}`: draw blocks of the components the person's screen has (cards, a
  diagram), and list them. They answer "answer in text" when the screen sent no catalog. A folder that does not want
  them lists the tools it does want in `tools:`.
* `plan_work { title?, items }`, `plan_check { id, status, note? }` and `plan_add { items, after? }`: **every root agent has a
  plan**, a chat included (ADR 0044). The plan is the conversation's state (journaled, kept by a task that continues
  another), each call returns the whole plan as short lines and draws it as a `Checklist` (or lines of text) on a screen
  that can, and a subagent has none. **A folder with `tools:` must list `plan_*` (or `*`) to get them**: they narrow by
  name like `ask_user`. See [`adam-ui`](../../crates/adam-ui/README.md#the-plan) for the words and the limits.
* **The conversation's tools.** A message from the orchestration layer's chat announces one MCP endpoint for the
  conversation (`thread-tools/v1`); whatever it lists is offered to the model at every turn under its listed name
  (the relayed tools of attached servers; not `get_ui_catalog`, which the model has as `ui_catalog`), through a
  `ToolSource` that `assemble` gives every agent, and that also describes `show` with the components of the
  conversation's screen. `show` refuses a `Choices` form (a dead form: ask with `ask_user` and `choices`). The URL
  is an MCP server's: **`MCP_ALLOW_INSECURE=true`** lets it be plain `http` on another host (a compose stack); https
  and loopback need nothing. No grant, or an expired one, offers nothing. A tool may say how long it can take
  (`_meta["thread-tools/v1"].timeoutSecs`): the call waits that long, at most **`THREAD_TOOLS_MAX_CALL_SECS`** (default 3600;
  60 s for a tool that says nothing), carries a `callId` that a retried step repeats, and a tool the orchestrator reports as
  a step (`reportsStep`) gets no step of the agent's. When the person mentioned agents, the instructions gain a "Mentioned
  agents" block (only then); see [`adam-ui`](../../crates/adam-ui/README.md) and
  [ADR 0015](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0015-tools-the-orchestrator-reports-long-calls-and-mentioned-agents.md).

**Sending while it works** (`steer/v1`, on the card): when a request activates the extension, a message that names the running task
is delivered to it and read at its next step, and a final answer written while one is unread takes another model turn instead of
ending the run, so a message sent during the last model call is answered; a finished task answers `-32004`, and without the
activation the message is refused as before ([`adam-a2a-runtime`](../../crates/adam-a2a-runtime/README.md#steering-a-running-task),
[ADR 0016](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0016-a-message-sent-to-a-working-task-is-steered-into-it.md)).

The card lists A2UI v1.0 (with `acceptsInlineCatalogs: true`), `ui-catalog/v2`, `thread-tools/v1`, `mentions/v1`, `steer/v1`, `steps/v1`,
`text-stream/v1` and `usage/v1` (`card_of`; and `commands/v1` when the folder has `commands/`, and `child-sessions/v1` when the root has a subagent, local or remote: `serve` adds it, with `maxOpen` the effective `SESSION_MAX_OPEN` that the root's `limits.max_open_sessions` may lower, **only when the backend serves it**, so a person's client can open, talk to and close a session on a helper: [`a2a-server.md`](../../docs/reference/a2a-server.md#child-sessions-child-sessionsv1). `agents()` gives `Agents::child_sessions(def.child_sessions())`; the control plane registers the helpers' starters beside the root's, and a worker steps the rounds), and `build/v1` (`card_of_folder`: the build's revision and the folder's digest, [ADR 0028](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0028-the-card-says-which-build-answers.md)), and, from `agents()` and only when the deployment profiles the root's model, `reasoning/v1`: the levels `MODEL_ALIASES_FILE` declares for `MODEL` (lowest first) and the level the folder's `reasoning_effort` or its `model_preset` resolved ([ADR 0063](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0063-a-reasoning-effort-is-one-setting.md)). A message that activates it must name one of them or the backend refuses it (`invalid params`, naming the levels) before anything is written; a level it takes becomes `vymalo.reasoningEffort` for the run. A model with no profile, or `reasoningEfforts: []`, lists nothing; a control plane assembles no model, so it lists no levels, and the service reads A2A messages as ones from a screen (`vymalo_inbound`, set in `agents`); an agent
whose messages carry none of that is not affected. **Every tool call is a step** (`tool:<call id>`, labelled with a
title a person reads (`Ask you`, an MCP tool's own `title`, a subagent's name capitalised, [ADR 0027](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0027-every-tool-has-a-title-for-its-step.md)); running, then completed, failed or waiting for the person; with the
call's arguments as `input` and its result as `output`, cut to 4 KiB and 8 KiB and **scrubbed of this process's secrets first**: the model's
key, the A2A tokens, the password of `DATABASE_URL` and the value of every environment variable whose name says it is a secret, which is
where the `${VAR}` values of an `mcp.json` come from; a secret is replaced where it stands as a value (`password=…`, a DSN's user and password) and kept where it is an identifier (`fn postgres_handler`), and the mark says `[redacted: secret removed, do not reuse]`; `redact::step_io`, [ADR 0011](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0011-a-tool-calls-step-carries-its-input-and-output.md))
to a client that activates `steps/v1` (the
orchestration layer's chat does when the card lists it), and a line of text to one that does not
([ADR 0007](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0007-progress-as-steps-and-streamed-text.md)): the MCP tools of the folder, `show`,
`ask_user`, and its subagents, which are `subagent` steps. **The model's answer is streamed** (`stream_text` is on, so every model
call is a stream) to a client that activates `text-stream/v1`: chunks while the model writes, then the whole text under the
stream's id, and the whole reply with the turn to one that does not (the same ADR; `adam-a2a-runtime`'s README says how).
**The tokens of every model call are reported** to a client that activates `usage/v1`, a subagent's under its step, and the
task carries its totals when it ends or waits ([ADR 0032](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0032-usage-per-model-call.md)): the provider is
`openai`, the model the alias, and the context window (its profile's `contextWindow`, else `DEFAULT_MODEL_CONTEXT_WINDOW`).

A folder that follows the **persona convention** (the body opens with `Your name is {{display_name}}.` and a line
`In one sentence: <summary>.`, the summary without `"` and ending at its first period) is greeted by the mock
models of this repository and of `another-agentic-system` in role: they build `Hi! I'm <name>. <summary>.` from
those two lines, so editing them changes the mocked answer. A live model follows the whole prompt; what it does
with it is not tested here.

`dev/agents/assistant/agent/` is a complete example, and the folder the stack's `agent` service mounts.
`dev/agents/researcher/agent/` is a second one: **a researcher** whose `mcp.json` names a web-search MCP server (the
mock of the orchestration layer's stack) and whose instructions tell the model to search, to cite every source as a
link, and, when the screen has the components, to show the sources as `Cards` (and how they relate as a `Mermaid`
graph) with `show` after reading the screen with `ui_catalog`. Both folders end with a section, **What the person
sees**: the words before a tool call are working notes, shown in the activity panel and not in the conversation;
the reply that ends the turn is the only text in it, so it is complete on its own and puts the result first; and
replies render as Markdown. (The orchestration layer's copy of the folders, `another-agentic-system`,
`dev/agents/*/agent`, is kept in step by hand, and has not taken this section yet.) A folder
of a few lines is enough:

```markdown
---
name: chat
description: A chat assistant.
card:
  name: Chat
---
Your name is Chat.
In one sentence: I talk things through with you.

Answer in short, plain sentences. If you cannot answer without something from the person, ask for
exactly that with `ask_user`.
```

## MCP servers from the folder

An `agent/mcp.json` (and one next to each subagent's file) names the MCP servers whose tools the agent gets,
named `<server>__<tool>`. Every worker connects them once at startup, before it serves. The format and the
rules are [`adam-mcp`](../../crates/adam-mcp/README.md)'s and
[MCP tools at run time](../../docs/reference/agent-files.md#mcp-tools-at-run-time-feature-mcp); this is how a folder
declares a web-search server for a researcher:

```json
{
  "mcpServers": {
    "search": {
      "type": "http",
      "url": "https://search.example.com/mcp",
      "headers": { "Authorization": "Bearer ${SEARCH_TOKEN}" },
      "tools": ["web_search"]
    }
  }
}
```

The agent then has the tool `search__web_search` (the allow-list `tools` keeps only what is listed; without it
every tool the server offers whose name fits is taken), and `tools: ['search__*']` in the instructions would
select them. A **researcher** is exactly this: a persona, a skill (`web-research`) and this `mcp.json`. The client
works against a *stateless* server too (`POST /mcp` answered with JSON, no `Mcp-Session-Id`, `405` for `GET` and
`DELETE`: the shape a small mock has), which `tests/` runs against (*verified 2026-10-01*, see
[Tests](#tests)); a server that streams its answers or keeps sessions works as well (`adam-mcp`'s own tests).

* **The process is non-dumpable.** At startup `adam-agent` calls `adam_service::harden::make_non_dumpable` (`prctl(PR_SET_DUMPABLE, 0)`,
  Linux), as `adam-coder` does: the command of a `stdio` MCP server (when the deployment allows one) is a process of the same user, and
  without it `cat /proc/<agent pid>/environ` would give it the model key, the database URL and every variable of the process. A failure is a
  warning in the log and not fatal.
* **Environment variables in `headers`**: `${SEARCH_TOKEN}` and `${VAR:-default}` read the process environment.
  Put credentials there. Unset and no default: exit 78 naming the variable, never its value.
* **Environment variables in a `url`** (`"url": "${SEARCH_URL}"`, so that one folder serves a laptop and a
  cluster) are refused unless the deployment sets `MCP_ALLOW_URL_VARS=true`: the MCP client library logs the URL
  it dials, so a secret in a URL would reach the logs. Use it for URLs that are not secrets.
* **Which kinds of server are allowed** is the deployment's, not the file's: a local process (`command`) needs
  `MCP_ALLOW_STDIO=true`, plain `http` to another machine needs `MCP_ALLOW_INSECURE=true` (development only);
  `https` and loopback need nothing. `type: sse` is not supported.
* **Files from a server: `"files": true`.** A server whose answers are pictures or documents (a headless
  browser's screenshot and PDF tools) says so in its entry. Each image, audio clip and embedded blob of its
  results is then a **file artifact of the run**, the shape `share_file` gives in `adam-coder` (one A2A `raw`
  part with `mediaType` and `filename`), named after the tool and a hash of its bytes (`browser_screenshot-3fa2c19b.png`:
  two screenshots never share a name), and the model reads
  one line,
  `Shared browser_screenshot-3fa2c19b.png (84.0 KiB, image/png). To show it in your answer, write ![description](browser_screenshot-3fa2c19b.png).` and, for an image, how to use it by its SHA-256 as the picture of an `ask_user` option and in a `show` `Image` block.
  A file is at most 4 MiB and a run shares at
  most 6 MiB; a subagent's files stay on the subagent's run. Without the key a file is described in a line and
  no byte of it is kept. [ADR 0033](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0033-files-from-mcp-results-are-shared-files.md),
  rules in [`adam-mcp`](../../crates/adam-mcp/README.md#files-files-true).
* **Instructions, timeouts and prompts of an MCP server.** What a server says when it initializes is appended to the agent's instructions once, at startup; `timeoutSecs` and `connectTimeoutSecs` set its own timeouts (capped by `MCP_MAX_CALL_SECS`); its prompts are commands named `<server>__<prompt>`, on the card and expanded when a message names one. A process with no workers (a control plane) connects no server, lists none, and refuses a message that names `/<server>__<prompt>` for a server of the folder's `mcp.json` (`invalid params`, one warning at start). See [`mcp.json`](../../docs/reference/agent-files.md#timeouts-instructions-and-prompts); the `dev/agents/painter` folder and `dev/painter-e2e.sh` show all three on a mock.
* **A server that is down** at startup stops the process with exit 69, so a supervisor restarts it until the
  server is up; a mistake in the files or in the policy is 78. A tool call that fails later is an error result
  the model reads, not a failed run.
* A **control plane** serves the card and starts runs, which needs no tools, so it connects no server and
  validates no MCP variable; only `all` and `worker` do.

## Configuration

Environment variables (`src/config.rs` is the reference for this binary's, and
[`adam-service`](../../crates/adam-service/README.md#environment) for the ones every agent binary reads the
same way; every problem is reported at once at startup):

| Variable | Meaning | Default |
|---|---|---|
| `ADAM_AGENT_DIR` | the agent folder; **required by every role**, and an existing directory (exit 78 naming the variable otherwise) | required |
| `ADAM_EXTRA_MCP_FILE` | roles that run workers: a file of extra MCP servers in the shape of `mcp.json`, added to the folder's own before they connect (an existing file, else exit 78; a name the folder already has is refused, exit 78). Same parser, `${VAR}`, `tools`, `optional` and policy as `mcp.json`; the variables it names are scrubbed from the tool-call steps like the folder's own (`redact::step_io_named`). See [`adam-assembly`](../../crates/adam-assembly/README.md#extra-mcp-servers-adam_extra_mcp_file) | unset: only the folder's servers |
| `ROLE` | what this process runs: `all`, `control-plane` or `worker` (see [Roles](#roles)) | `all` |
| `DATABASE_URL` | the run store: `postgres://`/`postgresql://`, `mongodb://`/`mongodb+srv://` or `sqlite://<path>` (one file, one process, `ROLE=all` only) | required |
| `MEMORY_URL` | roles that run workers: the deployment's L2 lesson store, named by the scheme its adapter takes (`mongodb://`/`mongodb+srv://`, `postgres://`/`postgresql://` or `redis://`/`rediss://` (TLS); any other scheme is exit 78, [ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) decisions 4, 11 and 12). Set: `si_recall` shows the audience's lessons after the L1 problems; a store that cannot be reached at startup is a warning and runs read L1 alone (Redis connects per call, so an unreachable server shows as a failed recall or record). The URL is never logged | unset: no L2 |
| `MEMORY_PROMOTION` | the promotion pass between L1 and L2 ([ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md) decision 7): `off`, `builtin` or `a2a`, case ignored. **`off` is the default** and reads no other `MEMORY_PROMOTION*` variable. Anything else is **exit 78**, as is `builtin` or `a2a` with no `MEMORY_URL` (no L2), no `SI_MEMORY_DIR` (no L1), or, for `a2a`, no `MEMORY_PROMOTION_URL` or no `MEMORY_PROMOTION_TOKEN`; a delegate variable beside `builtin` is exit 78 too. The pass runs as a scheduled run (a parked run, [ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)) whose state holds the watermark. **Slice P2 builds the schedule and the settings, not the adapters:** a valid `builtin` or `a2a` is refused at startup with exit 78 and a message that says the adapter is not built (the built-in pass needs a durable evidence store and a reviewer, the delegate is slice P3), so a deployment is never served with the pass silently off. Read by the worker roles of `adam-agent` and of `adam-coder`. **Breaking:** `WorkerConfig::promotion` is a new public field (a literal needs it) and `AgentError::Promotion` a new variant of a `#[non_exhaustive]` enum. | `off` |
| `MEMORY_PROMOTION_SCHEDULE` | a five-field cron expression for the pass, evaluated in UTC (the syntax of a schedule's `cron:`, [ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md) decision 7); a bad one is exit 78. A downtime runs one pass, not one for each missed due time | `0 */6 * * *` (every six hours) |
| `MEMORY_PROMOTION_URL` | `a2a` only: the delegate's A2A endpoint, `https`, or `http` on a loopback host (`localhost`, `127.0.0.1`, `[::1]`); credentials in the URL are refused. Never logged. Required with `a2a` | (none) |
| `MEMORY_PROMOTION_TOKEN` | `a2a` only: the delegate's bearer token, read from the environment of a Secret and never from a file; never logged or shown by `Debug`, and scrubbed from run steps like any variable named `*_TOKEN`. Required with `a2a`: no token means no delegation | (none) |
| `MEMORY_PROMOTION_TIMEOUT` | how long one pass may take before it is abandoned and counted as failed (the watermark does not move; the next due time tries again): whole numbers with a unit, largest first (`30s`, `10m`, `1h30m`); a bad value is exit 78 | `10m` |
| `MEMORY_PROMOTION_LABEL_KEY` | optional: the secret the L1 scope labels are keyed with (an L1 scope is filed in L2 as `l1:` and 16 hex digits of an HMAC-SHA-256 of its key, so a reader of L2 or a delegate sees how many scopes agreed and never which). Unset: a key derived one-way from `MEMORY_PROMOTION_TOKEN` (`a2a`) or a fixed tag (`builtin`, whose labels never leave L2). Changing it, or the token it derives from, files new evidence under new labels; nothing is lost | (derived) |
| `A2A_BEARER_TOKENS` | comma-separated accepted tokens (fail closed: none = no server) | required by `all` and `control-plane` |
| `PUBLIC_URL` | where clients reach the JSON-RPC endpoint (agent card) | required by `all` and `control-plane` |
| `A2A_PUSH_ALLOWED_URLS` | turns A2A push notifications **on** and names the webhooks they may reach: comma-separated URL prefixes or hosts ([`adam-service`](../../crates/adam-service/README.md#environment)); a client's webhook that matches none, is not `https` or is a private address is refused | unset: off, the card says so |
| `A2A_PUSH_ALLOW_PRIVATE` | also allow loopback, private and link-local webhooks and `http` to loopback: development only | `false` |
| `A2A_PUSH_GIVE_UP_AFTER_SECS`, `A2A_PUSH_REQUEST_TIMEOUT_SECS` | how long a notification may keep failing before delivery to that webhook is abandoned (1 to 604800), and how long one request may take (1 to 120) | `3600`, `15` |
| `A2A_CARD_SIGNING_KEY_FILE`, `A2A_CARD_SIGNING_KEY_ID`, `A2A_CARD_SIGNING_JKU` | a PKCS#8 PEM key (ECDSA P-256 or Ed25519) that signs the agent card, its `kid` (default: the key's thumbprint) and its `jku` ; the server serves the key set at `/.well-known/jwks.json` | unset: unsigned |
| `A2A_DOCS` | Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, public; `false` turns them off ([`adam-service`](../../crates/adam-service/README.md#environment)) | `true` |
| `ADAM_HOOKS_FILE`, `HOOKS_ALLOW_PROGRAMS` | the deployment's hook programs ([`adam-service`](../../crates/adam-service/README.md#environment), ADR 0050): the ones that apply to the agent this binary serves are started at startup, and the root and every subagent run them before the plugins the folder names. The filter is the **root agent's name**, and its set applies to every agent of the assembly, so an `agents` list naming only a subagent starts nothing (a warning names the program). Unset is no hook and behaves as before a program could be declared; a file that names one without `HOOKS_ALLOW_PROGRAMS=true` is exit 78, and so is a program that cannot start (fail closed, the message names it) | unset: no hook program |
| `LISTEN_ADDR` | bind address: the A2A server, or a worker's `/healthz` listener | `0.0.0.0:8080` |
| `ACTIVITY_LISTEN_ADDR`, `ACTIVITY_BEARER_TOKENS` | `GET /internal/activity` alone on a listener of its own, behind tokens of its own (none an A2A token; the address without tokens is exit 78), and gone from `LISTEN_ADDR` ([ADR 0083](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0083-the-activity-route-has-a-listener-and-tokens-of-its-own.md), `adam-service`) | unset: the route stays on `LISTEN_ADDR` behind the A2A tokens (deprecated) |
| `WORKERS` | runs advanced concurrently | `4` |
| `WORKER_ID` | lease identity of this worker: 1 to 128 of letters, digits, `.`, `_`, `-`, not starting with `.` | random per process |
| `MAX_PARALLEL_TOOL_CALLS` | the most tool calls of one model turn that run at the same time, 1 to 32 (else exit 78); a folder's `limits.max_parallel` may lower it for its agent, never raise it | `10` |
| `MODEL_SWITCH_CONFIRM` | whether a run asks its person before its first call on **another model, gateway or wire** than its last call's ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md), decision 5, amended 2026-11-29). `on`: the run says what the switch costs (the provider's cache is lost, so the next call reads the whole conversation again at full price; on another wire the conversation is written again; what the provider kept for the old model, such as encrypted reasoning, is dropped), parks on a question, and calls the new binding only after a yes; any other answer keeps the old model, or ends the run when the old one is not served here any more. `off`: it says the same and goes on. A switch nobody chose (the locked-model fallback, a later run that goes back to the agent's own model, a new default `MODEL`) and a run nobody can answer (a schedule's firing) never wait. Every switch is a journal record (`WorkerParts::switch_confirm`, **a new public field: a `WorkerParts` literal needs it**). `on` or `off`; anything else is exit 78 | `on` |
| `MODEL_URGENCY_CEILING`, `MODEL_URGENCY_FALLBACK`, `MODEL_URGENCY_RETENTION` | what a model call may wait for ([ADR 0098](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md), slice D1; no call is sent at another urgency than `interactive` yet, so these are read and checked and nothing more). `MODEL_URGENCY_CEILING`: the laziest urgency the deployment allows, `interactive` (no waiting anywhere), `deferred` or `bulk` (no ceiling). `MODEL_URGENCY_FALLBACK`: what a call does when its client cannot serve the urgency it asked for, `nearest` (the nearest more *immediate* level that is served, never a lazier one, with a log line and a note in the usage report that says what was `asked` and what was `served`) or `fail` (the call is refused with class `Unsupported`). A ceiling that lowers a call is not refused by `fail`. `MODEL_URGENCY_RETENTION`: `allow`, or `forbid` to never choose a mechanism that keeps data at the provider. Any other word is exit 78 | `bulk`, `nearest`, `allow` |
| `MODEL_PARK_LIMIT` | how long a run may wait on the model on a timer, from the first park in a row, before it fails with the last reason: a model call the gateway refused under `MODEL_AUTH=injector` parks the run and is made again ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md), [environment](../../docs/reference/environment.md)); whole seconds or a number with `s`, `m`, `h` or `d`, 60 s to 30 d (else exit 78) | `24h` |
| `MODEL_BASE_URL`, `MODEL_API_KEY` | OpenAI-compatible gateway (with `/v1`) and its key | required by `all` and `worker` (key may be empty) |
| `MODEL_WIRE` | the protocol the model gateway is spoken to in (ADR 0097): `responses`, `chat` or `anthropic` (the Messages API: `POST {MODEL_BASE_URL}/messages`, the base URL carries the gateway's prefix); any other word: exit 78. A setting that only fits `chat` (`MODEL_ECHO_REASONING`, a chat-only member of `MODEL_EXTRA_BODY`, and on `responses` a profile's `thinking_budget`) exits 78 on the other wires. **Breaking: the default is now `responses`; set `MODEL_WIRE=chat` for a gateway that speaks Chat Completions only** — **Behind a gateway that bridges Responses to chat** (AISIX forwards Responses unchanged only on a native provider surface: the `openai` adapter, or OpenRouter, Fireworks or DeepSeek when the key declares `apis.responses`; elsewhere, such as Together or DeepInfra, it drops `store`, the `allowed_tools` subset, `reasoning.summary` and `service_tier` and never reads `encrypted_content`), set `MODEL_WIRE=chat` or declare the native surface in the gateway. | `responses` |
| `MODEL` | model alias of the agent | required by `all` and `worker` |
| `MODEL_EXTRA_BODY` | a JSON object merged into every request of the agent's model (on `responses` it may not set `store`, `include`, `input`, `instructions` or `previous_response_id`, nor a chat-shaped member), for a flag that makes a gateway or model emit its reasoning: `{"reasoning_effort":"medium"}`, `{"thinking":{"type":"enabled"}}`, `{"chat_template_kwargs":{"enable_thinking":true}}`. **Not a secret** (it shows in the pod's environment). A request's typed reasoning level wins over the members its model's `reasoningWire` would duplicate (ADR 0063 decision 6). Not JSON, not an object, or a member the runtime owns (`model`, `messages`, `tools`, `tool_choice`, `stream`): exit 78 at startup, the message names the variable and never repeats the value | unset: nothing is added |
| `MODEL_ANTHROPIC_AUTH` | (`MODEL_WIRE=anthropic` only) how the key is sent: `x-api-key` or `bearer` (`Authorization: Bearer`, for a gateway that takes one); another word, or the variable on another wire: exit 78 | `x-api-key` |
| `MODEL_ANTHROPIC_VERSION` | (`MODEL_WIRE=anthropic` only) the `anthropic-version` header; exit 78 on another wire | `2023-06-01` |
| `MODEL_ECHO_REASONING` | (`MODEL_WIRE=chat` only) `reasoning_content` or `reasoning`: keep the model's reasoning in the run's history and send it back under that member name. For a provider that requires it (DeepSeek's thinking mode with tools answers a request without it with a 400); `false` or unset sends none, which is what almost every model wants. Anything else: exit 78 | unset: never sent |
| `MODEL_PROMPT_CACHE_KEY` | `off` or `conversation`: send each request's `prompt_cache_key` (a hash of the conversation id cut to 32 characters), so a gateway with a prompt cache routes one conversation's requests together; a `MODEL_EXTRA_BODY` member of that name wins. Anything else: exit 78 | `off` |
| `DEFAULT_MODEL_CONTEXT_WINDOW` | the context window of the model `MODEL` names, in tokens (1 to 9007199254740991), used only when its profile in `MODEL_ALIASES_FILE` names no `contextWindow` ([ADR 0088](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0088-the-context-window-follows-the-model-and-the-history-budget-is-200k.md)): what each `usage/v1` call report of a call on that alias says as `contextWindow`; a subagent whose `model:` names another alias takes its own profile's window, or reports none. Anything else: exit 78 | unset: the profile's window, else none |
| `MODEL_CONTEXT_WINDOW` | **deprecated** alias of `DEFAULT_MODEL_CONTEXT_WINDOW`: read only when that is unset, with one warning at startup; both set to different values is exit 78 | unset |
| `MCP_ALLOW_STDIO`, `MCP_ALLOW_INSECURE`, `MCP_ALLOW_URL_VARS` | what the folder's MCP servers may be (see above) | `false` each |
| `A2A_ALLOW_INSECURE_REMOTES` | roles that run workers: a remote subagent (`a2a:` in a subagent file) may be at plain `http` on another machine, such as a service of the same cluster (`AgentDef::allow_insecure_remotes`); without it such a URL is exit 78. **The messages and the bearer then cross the pod network in clear text**: protect it (a NetworkPolicy that admits only the caller, or mesh mTLS); plain `http` goes only to the card's own host, never from an `https` card. The subagent's token is `auth: bearer:VAR`, a variable of this process ([remote subagents](../../docs/reference/agent-files.md#remote-subagents-a2a)) | `false` |
| `MCP_MAX_CALL_SECS` | the longest one MCP server is waited for, a call and a connection each: what `timeoutSecs` and `connectTimeoutSecs` ask for and the defaults (60 s and 30 s) are lowered to it, and a value the file asks for is at least 1 s in `mcp.json` or the extra file (1 to 86400); a larger value is lowered to it, with a warning at startup | `900` |
| `THREAD_TOOLS_MAX_CALL_SECS` | the longest a call to a tool of the thread's tools endpoint is waited for, whatever time the tool says it may take (1 to 86400); a tool that says nothing is waited for 60 s | `3600` |
| `RUST_LOG` | log filter (JSON logs on stdout); when set it replaces the default whole, so `RUST_LOG=info` shows `rmcp` again | `info,rmcp=warn` (the MCP client library's per-connection lines are quiet; `adam_service::logging`) |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | the OTLP/HTTP collector, an absolute `http` or `https` URL with no user, password, query or fragment: the runtime's `adam.run` and `adam.child` spans are exported beside the JSON log ([ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md)); unset or blank means no exporter and no thread; a refused value is one warning at startup and tracing stays off | unset: off |
| `OTEL_SERVICE_NAME` | `service.name` of every exported span's resource | `adam` |

**`optional` and `tools:`**: a server marked `optional: true` that is skipped (down, no key, a missing allow-listed tool) has no tools, so a `tools:` entry of the agent that names one of them (`search__web_search`, `search__*`) makes the folder exit 78 at startup. Leave an optional server's tools out of `tools:`, or make the server required.

There is no `GITHUB_TOKEN`, no workspace and no placement: the agent has no worktree. Runs are not pinned to a
worker, so several workers share one database and any of them steps any run.

### Roles

`ROLE` is parsed with `adam_host::Role`. The components are `adam-service`'s (`all`: the A2A server and the
workers in one process; `control-plane`: the A2A server over a runtime that knows the agent as a starter only;
`worker`: the workers and a `/healthz` listener). Every role reads the folder: the control plane serves its card
and the workers run its prompt. Only the workers assemble the agent, so a mistake in `tools:`, a var or a
subagent shows on a worker (exit 78), and a control plane that has none still starts.

**Several agents, one database.** Runs are scoped by the agent's name: a service serves one agent, and a worker
claims only the runs of the agents it registered. So any number of `adam-agent` processes with different folders
can share one Postgres database. Two folders with the same `name` share their runs: that is what replicas of one
agent are.

## The process

```mermaid
sequenceDiagram
  participant M as main
  participant S as serve
  participant F as AgentFolder
  participant A as agents / assemble
  participant V as adam_service::serve
  M->>S: serve(Config, shutdown)
  S->>F: load(ADAM_AGENT_DIR), log `agent files`
  alt a role that runs workers
    S->>A: connect_mcp(policy), bind(ask_user, show, ui_catalog, plan_*) and the thread-tools source, model(client, alias)
    A-->>S: Agents { the whole agent }
  else control plane
    S->>A: the start-only half (name and init)
    A-->>S: Agents { the starter }
  end
  S->>V: serve(ServiceConfig, Agents + card, shutdown)
  V-->>M: Ok on a clean shutdown, else the error
```

```mermaid
stateDiagram-v2
  [*] --> ReadingFolder
  ReadingFolder --> Refused: no ADAM_AGENT_DIR, errors in the files, two agents (78)
  ReadingFolder --> Assembling: one agent, warnings logged
  Assembling --> Refused: an MCP server is down (69), the policy or the files refuse (78)
  Assembling --> Serving: assembled (a control plane skips this step)
  Serving --> Draining: SIGTERM
  Serving --> Failed: a component stops, Postgres is gone
  Draining --> [*]: exit 0
  Refused --> [*]
  Failed --> [*]
```

Startup logs one `agent files` line (`source=folder`, `path`: the directory that holds `agent/`, `digest`:
`sha256:...`, `agent`, `warnings`) and each warning as `path:line: warning: ...`; the same line `adam-coder`
logs. A mistake in the files stops the process before it connects to anything, exit code 78, with every finding
as `path:line: error: ...` in the one `adam-agent failed` line. A folder that declares `references:` logs one more
warning: this binary reads them and serves none (only `adam-coder` reads references).

Exit codes are `adam-service`'s: 0 after a clean shutdown, 78 configuration (including the folder and the files),
69 a dependency is unreachable (Postgres, an MCP server), 71 the OS refused something (a port), 70 internal (a
component stopped), 1 anything else. A failure is one structured log line with the whole cause chain, and
nothing on stderr.

## Export

`adam-agent export` writes the folder's runs as training records, one JSON Lines record per run
([ADR 0087](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md), the record is
[`adam-export`](../../crates/adam-export/README.md)'s). It serves nothing: no A2A server, no worker, no schedule, no
MCP server. Without `export` as its first argument the binary serves, as before.

```sh
ADAM_AGENT_DIR=dev/agents/assistant DATABASE_URL=sqlite:///var/lib/adam/adam.sqlite \
EXPORT_PSEUDONYM_KEY=... adam-agent export --require lang=rust --out runs.jsonl
```

| Flag | What |
|---|---|
| `--agent NAME` | an agent the folder registers: the root, or a subagent as `<root>/<name>` (repeatable). Default: every one |
| `--status done\|failed\|all` | which runs: `done` (default), `failed`, or `all` (every status, unfinished runs included) |
| `--require KIND=VALUE` | a facet every record must have, `lang=rust`, `dep=axum` (repeatable: all of them) |
| `--since RFC3339`, `--until RFC3339` | only runs last updated at or after, and before, an instant |
| `--include-compacted` | keep runs whose history a compaction replaced (with `--samples turn` they are kept anyway) |
| `--verified-only` | keep only runs that delivered a pull request whose head was verified: a run whose artifacts follow the exporter's outcome contract (`pull_request` with `verified: true`, [`adam-export`](../../crates/adam-export/README.md#the-outcome-contract)); a folder agent's runs have none unless its tools emit them |
| `--include-reasoning` | keep the reasoning text a run kept |
| `--samples run\|turn` | one record per run (`run`, the default), or one per assistant turn since the run's last compaction (`turn`): the request of that model call, its answer last, `train_on: "last"` and a `sample` field |
| `--max-tokens N` | leave out a record over `N` estimated tokens (characters / 4), whole, never cut (counted as `over_budget`) |
| `--out PATH` | write to `PATH` (created or truncated, mode `0600`) instead of standard output |
| `--help` | the usage, on standard output |

It reads `ADAM_AGENT_DIR` and `DATABASE_URL` as serving does, `ADAM_EXTRA_MCP_FILE` when set, and
`EXPORT_PSEUDONYM_KEY`: the key of the pseudonymous ids, read as bytes (set and empty: exit 78; unset: a random key,
said in the log, so the ids link to nothing else). No model or A2A variable is needed. The runtime registers the
starters a control plane registers (the root's and each subagent's), which is what joins a run's transcript.

Every string is scrubbed of the secrets the process holds: the password of `DATABASE_URL`, the value of every
variable named like a secret (`MODEL_API_KEY`, each of `A2A_BEARER_TOKENS`, ...) and of every variable the folder's
`mcp.json` reads (`redact::export_secret_values`). The log is on standard error, and the summary is its one
`export finished` line (`seen`, `written`, `filtered`, `not_a_conversation`, `unreadable`, `over_budget`, `turns_lost_to_compaction`,
`inexact`). Exit codes: 0, 64 for a
wrong command line, otherwise as serving (78 configuration or files, 69 a store that is down, 71 an `--out` that
cannot be created). `--current-tools` (attach the agent's current prompt and tools) is not available yet: it is a
usage error (64), and a record says `tools_source: "none"`.

`sqlite://` holds one process per file: stop the process that serves the file before exporting it.

## Library

The binary is `main.rs` over a small library, so everything it does is testable without a process:

| Item | What |
|---|---|
| `Config::from_env()`, `from_lookup` | the environment as above; `Config { service: ServiceConfig, agent_dir, worker: Option<WorkerConfig { model, mcp, extra_mcp_file, allow_insecure_remotes }> }` (`WorkerConfig` gained `allow_insecure_remotes`: a struct literal of it needs the field) |
| `serve(config, shutdown)` | the process: folder, card, assembly, then `adam_service::serve` |
| `folder::load(path)`, `folder::log(&folder)` | read the folder (every diagnostic in the error), say which files run |
| `card_of(&def, &public_url)`, `card_of_folder(&folder, &public_url)` | the A2A card the files declare; the second also declares `build/v1` (the revision and the folder's digest). `build_version()`, `BUILD_REVISION`, `VERSION` |
| `assemble(def, model, alias, &policy)` | connect the MCP servers, bind `ask_user`, `show`, `ui_catalog` and the plan tools and the thread-tools source (the `policy` is also the one for the thread-tools URL), give the root and each subagent the model: the `Assembly`. `assemble_with(.., step_io)` also says how the tool-call steps report their input and output, and `assemble_limited(.., step_io, max_parallel)` how many tool calls of a turn run at once (`MAX_PARALLEL_TOOL_CALLS`; `WorkerParts::max_parallel` carries it: **a new field, a literal built by hand needs it**). `assemble_limited_with_profiles(.., profiles)` also gives the assembly the deployment's `MODEL_ALIASES_FILE` profiles, so a folder's `reasoning_effort` and `model_preset` resolve (ADR 0063/0064); `WorkerParts::profiles` carries them (**a new field too**), and `serve` fills both. `WorkerParts::parking` (**a new field**) is how every agent waits on a model that refused it ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)): `serve` fills it from `MODEL_PARK_LIMIT` and, with `MODEL_AUTH=injector`, parks on a gateway that cannot be reached |
| `redact::step_io_named(&config, vars, &names)`, `redact::secret_values_named` | the same, and also the variables in `names` whatever their names look like (`AgentDef::mcp_env_references`: what the folder's and the extra file's servers read as `${VAR}`); `serve` uses it |
| `redact::step_io(&config, vars)`, `redact::secret_values` | the `StepIo` that scrubs the secrets of the configuration and of the environment variables `vars` (`redact::process_vars()` in `serve`: the process's, without what is not text) from the input and output of every tool-call step; `WorkerParts::step_io` carries it |
| `agents(def, card, workers)` | the `Agents` for `adam_service::serve` or a composition of your own: the whole agent with `workers: Some(WorkerParts)`, its starter with `None` |
| `AgentError`, `exit_code(&err)` | why a step failed, and the exit code of a chain of causes |

## Image and compose

`adam-agent` ships **inside the existing `coder` image** (`ghcr.io/vymalo/another-adam-rs/coder`): its
[Dockerfile](../../docker/coder/Dockerfile) builds and installs both binaries, and the entrypoint stays
`adam-coder`. A service that serves a folder runs the same image with the entrypoint overridden and the folder
mounted (read-only, readable by uid 10001):

```sh
docker run --rm --entrypoint tini \
  -v "$PWD/dev/agents/assistant/agent:/etc/adam/agent:ro" -e ADAM_AGENT_DIR=/etc/adam/agent \
  -e DATABASE_URL=... -e MODEL_BASE_URL=... -e MODEL_API_KEY=... -e MODEL=... \
  -e A2A_BEARER_TOKENS=... -e PUBLIC_URL=... -p 8080:8080 \
  ghcr.io/vymalo/another-adam-rs/coder:sha-<7> -- adam-agent
```

There is no second package: a new GHCR package is private until its owner makes it public, and a lean image of its
own (the coder's image carries the workspace toolchains, which a chat agent does not use) can come later. Stdio MCP
servers that need `node` or `python` need an image that has them (`MCP_ALLOW_STDIO=true` allows the kind; the image
brings the program). The coder image sets **no** `MCP_ALLOW_STDIO`: it belongs to the coder's own deployment, so an
`adam-agent` run from the image refuses local-process servers unless its deployment sets it.

`compose.yaml` has the service `agent` (profile `app`): the example folder `dev/agents/assistant/agent` mounted
at `/etc/adam/agent`, the model `mock-assistant` of the WireMock mock, the coder's database (runs are scoped by the
agent's name), port 8084 (`AGENT_PORT`), `AGENT_FOLDER` to mount another folder. A fourth agent is a folder and the
same dozen lines. `dev/agent-e2e.sh` runs "hi" through it and restarts it on an edited copy of the folder. See
[Run it locally](../../docs/how-to/run-locally.md). CI
(`.github/workflows/coder.yml`) builds the image once and smoke-tests both binaries in it:
`docker/coder/test/container-smoke.sh` for `adam-coder` and `docker/coder/test/agent-smoke.sh` for `adam-agent`
(no folder: exit 78; the example folder mounted: the card, `401` without a token, a completed task against a stub
model, `tini` as PID 1, SIGTERM exits 0), then the compose scenarios.

## Tests

* The subscriber is `adam_otel::init`; its two cases (no endpoint builds nothing; one reaches a loopback collector)
  are tested in [`adam-otel`](../../crates/adam-otel/README.md), once for every binary.
* `src/config.rs`: `ADAM_AGENT_DIR` required by every role and an existing directory, every problem at once,
  a control plane that needs no model, `DEFAULT_MODEL_CONTEXT_WINDOW` read by the workers (a bad value, or a different one in its deprecated alias `MODEL_CONTEXT_WINDOW`, is exit 78),
  `A2A_ALLOW_INSECURE_REMOTES` off by default, read by the workers and a boolean, secrets hidden from `Debug`;
  `src/serve.rs`: the switch reaches the binding of the folder's remote subagents (off: refused; on: bound). The
  `schedules` component is `adam_schedule::reconcile_until_stopped`, tested in `adam-schedule`.
* `tests/agent.rs` (in-process, over the in-memory store, scripted models): a folder's `after: 1s` schedule fires the
  agent with its prompt as a person's message (and a control plane has no `schedules` component); the card is the folder's, and lists the screen's three extensions, `steps/v1`, `text-stream/v1` and `usage/v1`; **a chat
  folder answers "hi" in role over A2A** (the task completes with the greeting its two persona lines give, the
  model is sent the folder's rendered prompt and the screen's and the plan's six tools only; `a_folder_agent_without_tools_offers_the_plan_tools`: a `plan_work` call keeps a plan, and `tools:` narrows them); an edited folder says the edited words; `ask_user`
  parks the run as `input-required` and the answer resumes it; a control plane starts a run that a worker over the
  same store completes; the tools of an `mcp.json` server are offered and a call reaches the server with the
  token from the environment; **the screenshot of a `files: true` server reaches the A2A client as a file
  artifact** (one `raw` part, `image/png`, `screenshot-<hash>.png`) while the model reads one line; `${VAR}` in a URL is
  refused unless allowed; the exit code of a server that is down
  (69), a refused policy and an unset variable (78); a local subagent runs as a child run; **a remote subagent a
  deployment points at** (`a2a:` at an in-cluster `http` URL, `auth: bearer:VAR`) is refused (78) until the token is
  given and plain `http` allowed, then assembles; an unknown tool, a var
  without a value and a bad alias are refused at assembly; every diagnostic of a broken folder, two agents in one
  folder and a warning. **A researcher** on a stateless web-search MCP server (`tests/common`: `SearchServer`,
  `POST /mcp` with JSON responses, no session id, `405` for `GET`/`DELETE`, one tool `web_search`) gets
  `search__web_search` with the server's own schema, carries the token from the environment, and the model names
  the source from the results; an empty search and a failing one are results the model reads. **The researcher
  the repository ships** (`dev/agents/researcher/agent`, its search server pointed at the test's) loads without a
  warning and, scripted the way a good model follows its instructions (search, `ui_catalog`, `show`), **answers
  with its sources as cards and a graph on a screen that draws them**: one `ui` artifact (`application/a2ui+json`)
  under the screen's `catalogId` whose components all validate against version 3 of the web's catalog (a copy in
  `crates/adam-ui/tests/fixtures`), the prompt carries the instruction to show, and the model read the screen's
  five components; on a screen of catalog version 2 (no `Cards`) or with no catalog, `show` is refused to the
  model as an error result, the run goes on in words, and there is no artifact.
* `tests/binary.rs` (the binary as a process; the cases that need a database use `ADAM_TEST_POSTGRES_URL` and are
  skipped without it): no `ADAM_AGENT_DIR` (exit 78, every other problem listed with it), a missing, invalid or
  two-agent folder (78 with `path:line`, before anything connects), Postgres unreachable (69, no password in
  the output), the card and `/healthz` served and a clean SIGTERM, **a chat folder answering "hi" in role through
  the official A2A client against a model scripted by the prompt, and the same database after an edit and a
  restart saying the edited words**, a researcher answering with its source through a stateless MCP server, `MAX_PARALLEL_TOOL_CALLS` at 1 and at 2 read in the model's request (the `after_previous` property and sentence absent and present), a control plane and a worker in two processes completing a task over one
  database, and the MCP cases of the section above as a process.
* Export: `src/export.rs` (`only_a_first_argument_export_is_the_subcommand`, `the_export_parses_the_contract_s_flags`,
  `the_export_needs_the_database_and_the_folder_only`, `the_export_s_secrets_are_the_database_password_and_the_named_variables`);
  `tests/binary.rs` `export_writes_the_runs_of_the_folder_as_records` (SQLite, no service): a chat folder serves one
  task, then `export --out` with only `DATABASE_URL`, `ADAM_AGENT_DIR` and `EXPORT_PSEUDONYM_KEY` writes it as one
  record (mode `0600`, the pasted A2A token scrubbed, a pseudonym id, the same under the same key on stdout), the
  summary on stderr; `--bogus` is 64 and an empty key 78. The parser itself is tested in `adam-service`.
* The mock models `mock-assistant` (`dev/wiremock/mock-openai/mappings/agent-script.json`) and `mock-researcher`
  (`researcher-cards.json`, the script of `[mock:cards]`) are probed by the `compose` job of `ci.yml`; the container
  smoke test and the compose scenarios (`dev/agent-e2e.sh`, and `dev/agent-cards-e2e.sh`, which serves the researcher
  folder on `mock-researcher` and checks the cards and the graph, and the words alone on a screen without them) run
  in `coder.yml` (see above).

Child sessions (slice 6 part c; `tests/binary.rs`): the card of `all` and of `control-plane` lists the helper with the effective `maxOpen` (the file asks 50 and cannot raise the deployment's 8), a folder without a subagent lists nothing, and a person's session, started with the official client on a control plane and worked by a worker process (then in `all`), runs round 1, keeps the conversation in round 2, closes, refuses a message after the close and refuses a client that did not activate the extension. A person's `start.config` is held to the same bounds on a control plane as on a worker (`AgentDef::session_bounds`; `serve` gives the definition `SESSION_*` and `MAX_PARALLEL_TOOL_CALLS`): `tests/agent.rs` `a_control_plane_knows_the_bounds_a_worker_binds` and `a_start_config_on_a_control_plane_is_admitted_by_the_workers_bounds` (a control plane and a worker over one store: a config within the helper's bounds is admitted and recorded in the header, one above is refused naming the option). The numbers are the same on both roles; the **tool names are not**: a control plane knows none and checks the shape of `tools` / `denyTools`, while a worker refuses a concrete `deny_tools` name no tool of the helper has and a `tools` entry that selects nothing — the folder agent adds the thread-tools source, which declares the contract's tools it knows by name and the shape `*__*` of the tools it relays from a server a person attached, so the worker's set is complete and `tools: ["github__*"]` is admitted.

Session limits ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md) slice 4): `SESSION_MAX_OPEN`, `SESSION_MAX_WORKING`, `SESSION_MAX_ROUNDS` and `SESSION_IDLE_DAYS` are read by every role (exit 78 when bad); the folder's root `limits.max_open_sessions`, `max_working_sessions` and `max_session_rounds` may lower them. A folder with subagents logs the effective values once (`session limits`). Tests: `session_settings_reach_the_agent_the_process_serves`, `a_bad_session_setting_exits_78_for_every_role`.

## Configuration file

Besides the environment, `adam-agent` reads an optional YAML or JSON file ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)): `--config <path>`, else
`ADAM_CONFIG`, else `/etc/adam/adam.yaml` when it exists. Every variable is also a key (`adam_agent::config::keys()`, the
rows of `adam_service::KEYS` and its own); the environment wins, a blank variable is unset, a secret is written
`${VAR}` or `${file:/path}`, and an unknown key or a bad value is exit 78 on standard error before the logger starts
(`log.filter` and `otel.*` are read from the file too). The startup log names the file and the keys it gave, never
their values. With no file nothing changes. `adam_agent::Config::from_settings` reads through the loader;
`from_env` and `from_lookup` are as before. `tests/config_table.rs` keeps the table whole: every variable the parser
asks for is a row and each row is asked for, the reference page lists the same names, each key alone in a file equals its
variable alone, a table default equals the parser's own, and a deprecated alias has no key. The deprecated aliases
have no key and are read from the environment only.

### The `config` command and the schema (ADR 0099, slice C3)

`adam-agent config print [--sources]` prints the configuration in force as YAML (each key some layer set, every secret as
`"<redacted>"`; `--sources` ends each line with `# default`, `# file` or `# env`). `adam-agent config print --emit-file [PATH]`
writes a file for the current environment, secrets as `${VAR}` references and never values, to adopt an environment-only
deployment. `adam-agent config check` loads the file and the environment, runs this binary's own parser and lists every
problem; exit 0 when it is valid, 78 when it is not, 64 for a wrong command line. `--config <path>` works before and after
`config`. None of them starts a logger, a listener or a connection.

The JSON Schema of the file is `docs/reference/adam-agent.config.schema.json` (`adam_agent::config::SCHEMA_URL` is its `$id`), generated
from `adam_agent::config::keys()`; `ADAM_UPDATE_GOLDEN=1 cargo test -p adam-agent --test config_schema` rewrites it. The examples are
`docs/reference/config-examples/adam-agent.*`. `tests/config_schema.rs` proves the committed schema equals the generated one,
that it agrees with the loader on every key, that every example validates, and the redaction and `--emit-file` rules;
`tests/config_command.rs` runs the process: exit codes, every problem at once, `--config` on both sides, and a planted
secret that no output holds.
