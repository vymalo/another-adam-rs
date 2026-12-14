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

It is the one binary over [`adam-service`](../../crates/adam-service/README.md), with two [profiles](#profiles); the
process (the store, the roles, the notifications, the exit codes) is the same code. What is different is the agent: the
`coder` profile ([`adam-coder`](../../crates/adam-coder/README.md)) has an embedded one and nine tools of its own
written in Rust (a worktree, its files, checks, a pull request); the `chat` profile has **none of its own**, and the
only tools it brings are the person's screen and a plan: `questions`, `show`, `ui_catalog`, `plan_work`, `plan_check` and `plan_add`
([`adam-ui`](../../crates/adam-ui/README.md)). Everything else an agent can do comes from its folder, and from the servers
attached to the conversation: an agent whose `tools_loading` is `lazy` (the default) or `searchable` has their tools behind
one searchable loader, `load__group__mine`, except the contract's own tools and the ones the orchestrator lists with
`loading: eager` (a server the deployment attaches by default); an `eager` agent has them all in
every request (ADR 0066, S2; `BoundDef::attached_tools` of [`adam-assembly`](../../crates/adam-assembly/README.md)).

## Profiles

Both profiles register one compiled plugin, `audit`. A folder that lists `plugins: [audit]` gets one log line per observed
event, and an OTLP log record with an endpoint configured. Any other plugin name is exit 78. See
[`adam-coder`](../../crates/adam-coder/README.md#plugins).

`ADAM_PROFILE` picks one profile when the process starts (ADR 0109, decision 7). It is read from the environment, before the
configuration file, because it decides which table of settings the file is read against.

| Profile | Agent folder | Tools | Tiers | Settings |
|---|---|---|---|---|
| `chat` (default) | `ADAM_AGENT_DIR`, required | the built-in tools, and the folder's `mcp.json` | up to `MAX_ACCESS_TIER` (default `auto`): the card lists `access-tier/v1` and the agent's tools keep to the tier of the message ([`adam_assembly::tier`](../../crates/adam-assembly/README.md)) | the shared settings, `MAX_ACCESS_TIER` and `A2A_ALLOW_INSECURE_REMOTES` |
| `coder` | the folder embedded in the binary, or the one `ADAM_AGENT_DIR` names | the coder's tools (worktree, files, commands, checks, git, pull request) | the access tiers of ADR 0106, from `auto` | the shared settings and [the coder's](../../docs/reference/environment/06-the-coder.md) |

Under `chat` a tool needs the tier its name says: the file tools that write need `edits`, the tools that look, read or ask need `plan`, a tool of an MCP
server is `plan` when its name starts with a reading word (`get_`, `list_`, `search_`, `read_`) and `auto` otherwise, and a tool nobody knows needs `auto`.
So with the default cap a message that names no tier changes nothing, and a person who picks `plan` or `edits` has every other call refused with the reason.
`WorkerParts` has a new field, `max_access_tier` (`adam_a2a::AccessTier`, `Auto` by default in the binary): a host that builds it by hand adds it. The card lists `uploads/v1`
under both profiles ([the setting](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md)).

Any other value of `ADAM_PROFILE` is exit 78. So is a setting that belongs only to the other profile (for example
`GITHUB_TOKEN` under `chat`, or `A2A_ALLOW_INSECURE_REMOTES` under `coder`): the message names the variable and never its
value. Variables other programs read too (`GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`) never count. `adam-egress` and the
git sandbox stay separate processes; the coder runs with them as sidecars. The `adam-coder` binary and its image no longer exist: an
`AgentConfig` with `binary: adam-agent` keeps working, and the coder is the same binary with `ADAM_PROFILE=coder`.

## MCP servers from the folder

An `agent/mcp.json` (and one next to each subagent's file) names the MCP servers whose tools the agent gets,
named `<server>__<tool>`. Every worker connects them once at startup, before it serves. The format and the
rules are [`adam-mcp`](../../crates/adam-mcp/README.md)'s and
[MCP tools at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#mcp-tools-at-run-time-feature-mcp); this is how a folder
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
[Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#tests)); a server that streams its answers or keeps sessions works as well (`adam-mcp`'s own tests).

* **The process is non-dumpable.** At startup `adam-agent` calls `adam_service::harden::make_non_dumpable` (`prctl(PR_SET_DUMPABLE, 0)`,
  Linux), as the `coder` profile does: the command of a `stdio` MCP server (when the deployment allows one) is a process of the same user, and
  without it `cat /proc/<agent pid>/environ` would give it the model key, the database URL and every variable of the process. A failure is a
  warning in the log and not fatal.
* **Environment variables in `headers`**: `${SEARCH_TOKEN}` and `${VAR:-default}` read the process environment.
  Put credentials there. Unset and no default: exit 78 naming the variable, never its value.
* **Environment variables in a `url`** (`"url": "${SEARCH_URL}"`, so that one folder serves a laptop and a
  cluster) are refused unless the deployment sets `MCP_ALLOW_URL_VARS=true`: the MCP client library logs the URL
  it dials, so a secret in a URL would reach the logs. Use it for URLs that are not secrets.
* **Which kinds of server are allowed** is the deployment's, not the file's: a local process (`command`) needs
  `MCP_ALLOW_STDIO=true`, plain `http` to another machine needs `MCP_ALLOW_INSECURE=true` (development only); an `https` server of a private CA needs `MCP_CA_FILE` (a PEM file of its CA), the way to reach the thread tools in the cluster;
  `https` and loopback need nothing. `type: sse` is not supported.
* **Large files by reference (`uploads/v1`).** A file over the inline threshold (the folder's `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB; `WorkerParts::inline_upload_threshold`) goes to the conversation's file store instead of into the run: a file of a `files: true` result (up to 256 MiB, where inline stays 4 MiB) and a text file the agent gives with **`share_text`** (opt-in: put `share_text` in the folder's `tools:`; it takes `name` and `content` or the `output_id` of a kept output). It needs a message that activated `uploads/v1` and a thread-tools grant; without them a file over the threshold is refused with a sentence, never inlined, and a deployment that never activates the extension behaves as before. **`WorkerParts` has a new field, `inline_upload_threshold`**: a struct literal needs it (use `adam_service::inline_upload_threshold`).
* **Files from a server: `"files": true`.** A server whose answers are pictures or documents (a headless
  browser's screenshot and PDF tools) says so in its entry. Each image, audio clip and embedded blob of its
  results is then a **file artifact of the run**, the shape `share_file` gives in the `coder` profile (one A2A `raw`
  part with `mediaType` and `filename`), named after the tool and a hash of its bytes (`browser_screenshot-3fa2c19b.png`:
  two screenshots never share a name), and the model reads
  one line,
  `Shared browser_screenshot-3fa2c19b.png (84.0 KiB, image/png). To show it in your answer, write ![description](browser_screenshot-3fa2c19b.png).` and, for an image, how to use it by its SHA-256 as an attachment of a `questions` option and in a `show` `Image` block.
  A file is at most 4 MiB and a run shares at
  most 6 MiB; a subagent's files stay on the subagent's run. Without the key a file is described in a line and
  no byte of it is kept. [ADR 0033](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0033-files-from-mcp-results-are-shared-files.md),
  rules in [`adam-mcp`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#files-files-true).
* **Instructions, timeouts and prompts of an MCP server.** What a server says when it initializes is appended to the agent's instructions once, at startup; `timeoutSecs` and `connectTimeoutSecs` set its own timeouts (capped by `MCP_MAX_CALL_SECS`); its prompts are commands named `<server>__<prompt>`, on the card and expanded when a message names one. A process with no workers (a control plane) connects no server, lists none, and refuses a message that names `/<server>__<prompt>` for a server of the folder's `mcp.json` (`invalid params`, one warning at start). See [`mcp.json`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#timeouts-instructions-and-prompts); the `dev/agents/painter` folder and `dev/painter-e2e.sh` show all three on a mock.
* **A server that is down** at startup stops the process with exit 69, so a supervisor restarts it until the
  server is up; a mistake in the files or in the policy is 78. A tool call that fails later is an error result
  the model reads, not a failed run.
* A **control plane** serves the card and starts runs, which needs no tools, so it connects no server and
  validates no MCP variable; only `all` and `worker` do.

## Signing: the process's own leaf, and the person's envelope

Every profile (`chat` and `coder`) holds a signing leaf of its own when `LEAF_SOURCE` is `issuer` or `files` (ADR 0109).
The key is made in memory at start and never written to disk or to the environment; the process is made non-dumpable
first thing in `main` (the result is logged once the logger exists). `LEAF_SOURCE=none`, the default, holds no leaf, for
a local run. The settings, the readiness route and the wire are on
[the signing page](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-processs-own-leaf-and-the-signature-of-a-model-call).

* **Readiness.** `GET /readyz` is 503 until the first leaf and again once the last one ended, 200 between; `/healthz` stays
  liveness. With no leaf source it is 200.
* **`MODEL_AUTH=leaf`**, the default with a leaf source, signs the body of each model call in process: one signed message
  up to 4,096 bytes, else a signed stream with a `Stream-Header`; the claims carry the method and the request's path;
  the call is valid for 60 s. No key and no bearer is sent, and `X-Run-Id`, `Prompt-User-Signature` and `Prompt-Binding`
  pass unchanged. A process with no valid leaf fails the call with a transient error and sends nothing. `key`, `device`
  and `injector` stay as other modes. `MODEL_AUTH=leaf` without a leaf source is exit 78.
* **The person's envelope** still says who pays: every model call carries the person's `Prompt-User-Signature` and
  `Prompt-Binding` from the message's `prompt-statement/v1` entry
  ([the calls](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-persons-signature)).
* The binary exits 78 on any `TURN_*` or `RUN_CERT_*` setting (env, or `signing.turn.*` and `run_cert.*` in the file),
  naming it. `tests/config_table.rs` proves the refusal on every role (`a_retired_signing_setting_is_refused_on_every_role`).
* Tests: `crates/adam-service/tests/leaf_signing.rs` (readiness before and after the first leaf, no key on disk or in the
  environment, a signed message and a signed stream that verify with `adam-cose-stream`, an expired leaf sends nothing)
  and `tests/leaf_config.rs` (`MODEL_AUTH=leaf` without a leaf source is exit 78).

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
    S->>A: connect_mcp(policy), bind(questions, show, ui_catalog, plan_*) and the thread-tools source, model(client, alias)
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
`sha256:...`, `agent`, `warnings`) and each warning as `path:line: warning: ...`; the same line the coder profile
logs. A mistake in the files stops the process before it connects to anything, exit code 78, with every finding
as `path:line: error: ...` in the one `adam-agent failed` line. A folder that declares `references:` logs one more
warning: this binary reads them and serves none (only the `coder` profile reads references).

Exit codes are `adam-service`'s: 0 after a clean shutdown, 78 configuration (including the folder and the files),
69 a dependency is unreachable (Postgres, an MCP server), 71 the OS refused something (a port), 70 internal (a
component stopped), 1 anything else. A failure is one structured log line with the whole cause chain, and
nothing on stderr.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md):

- [The agent folder](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#the-agent-folder)
- [Configuration](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#configuration)
- [Export](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#export)
- [Library](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#library)
- [Image and compose](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#image-and-compose)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#tests)
- [Configuration file](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#configuration-file)
