# adam-mcp

The servers of an agent's `mcp.json` as tools an [`LlmAgent`](../adam-llm-agent/README.md) can call. Slice S11
of the authoring layer ([`docs/reference/agent-files.md`](../../docs/reference/agent-files.md)); the wiring into an agent (whose tools
they are, and the checks at `bind`) is [`adam-assembly`](../adam-assembly/README.md#mcp-tools-feature-mcp), behind
its feature `mcp`.

It is an MCP **client** over the official Rust SDK, [`rmcp`](https://crates.io/crates/rmcp). It connects to
every server of a config at startup, lists their tools, and gives each one back as a `Tool` named
`<server>__<tool>`. Everything that can be wrong with the files, the environment or the policy is found
**when the process starts**; a server that is down is a startup error and not a tool that fails later.

## Use

```rust
use adam_mcp::{Env, McpPolicy, McpServers};

// `config` is the `McpConfig` of an `mcp.json`, as `adam-agent-fs` parsed it.
let servers = McpServers::connect(
    &config,
    &Env::new().var("LINEAR_API_TOKEN", token),   // `${LINEAR_API_TOKEN}` in the file; else `Env::source` (the process environment)
    &McpPolicy::default().allow_stdio(true),      // local processes are refused unless the deployment opts in
)
.await?;                                          // every server connected and listed, or an error

let tools: ToolSet = servers.tools();             // `linear__list_issues`, `fs__read_file`, ...
servers.shutdown().await;                         // or drop the servers and their tools
```

`adam-assembly` does this for each agent (`AgentDef::connect_mcp`); use this crate directly for a client of your
own.

| Item | What |
|---|---|
| `McpServers` | `connect(&McpConfig, &Env, &McpPolicy)`, `tools()` (a `ToolSet`), `names()`, `instructions()` (what the servers said about themselves, bounded and scrubbed: see *Server instructions*), `instructions_by_server()` (the same sections per server, for a host that loads some servers only sometimes), `prompt_commands()` (the prompts as commands: see *Prompts as commands*), `shutdown()`; `Debug` shows server and tool names only |
| `PromptCommand`, `PromptError`, `MAX_SERVER_INSTRUCTIONS_BYTES`, `MAX_INSTRUCTIONS_BYTES` | one prompt of a server as a command (`name()`, `description()`, `argument_hint()`, `server()`, `expand(&[String])`, `expand_text(&str)` for what a person typed), why it could not be expanded (`Invalid` or `Unavailable`), and the limits of the two features (2 KiB a server, 8 KiB in all; how many commands an agent serves is for `adam-service`) |
| `McpPolicy` | what the deployment decides: `allow_stdio` (default off), `allow_insecure` (off), `allow_url_secrets` (off: no `${VAR}` in a `url`; if on, filter the `rmcp` log target), `inherit_env` (off), `connect_timeout` (30 s), `call_timeout` (60 s; the agent's time limit for an MCP tool is `call_timeout` + `connect_timeout` + 10 s, 100 s by default, `Tool::time_limit`: a call that has to dial again, or dials for itself, is within the limit; a server's own `timeoutSecs` and `connectTimeoutSecs` replace both for it), `max_call` (900 s, `DEFAULT_MAX_CALL`: the most one server of an `mcp.json` is waited for, for a call and for a connection each, **whoever asked for the value**: a file's key, the `call_timeout` and `connect_timeout` defaults, or a value a host set in code; one lowered is a warning; never under 1 s; the `MCP_MAX_CALL_SECS` of the binaries), `thread_tools_max_call` (3600 s: the cap a caller puts on a call to the thread-tools endpoint), `result_bytes` (16 KiB, `DEFAULT_RESULT_BYTES`, never under `MIN_RESULT_BYTES`, 256: the most of a result the model reads **whole**; a longer text is kept and shown as a first page within it, see *A call*; the coder sets its `CHECK_OUTPUT_TAIL_BYTES`, so an MCP result and a command's output have one bound, ADR 0090), `bearer_per_call(server, origin, Arc<dyn CallBearer>)` (a server name plus an origin bound to a bearer per call: see *A bearer per call*); `Debug` names the bindings (server and origin) and never a token |
| `CallBearer` | the deployment's trait: `for_listing()` and `for_call(tool, &arguments)`, each a `SecretString` or a `ToolError` |
| `Env` | values for `${VAR}`, taken before its source; held as secrets, `Debug` shows the names and the source's kind only. `Env::source(DynSecretSource)` replaces the source, the process environment (`adam_core::ProcessEnv`) by default; `adam_core::NoSecrets` refuses every name (ADR 0047) |
| `Error` | closed enum, every variant names the server and none carries a value from a variable: `Var`, `StdioNotAllowed`, `SseUnsupported`, `Url`, `UrlSecret` (names the variable), `Header`, `Name`, `Spawn`, `Connect`, `ListTools`, `UnknownTool`, `BearerBinding` (a bearer-per-call binding the file or the bearer does not fit) |
| `VarProblem`, `UrlProblem` | closed enums inside `Error::Var` and `Error::Url` |
| `DEFAULT_RESULT_BYTES`, `MIN_RESULT_BYTES` | 16 KiB and 256 bytes: the default and the floor of `McpPolicy::result_bytes` (ADR 0090) |
| `MAX_RESULT_BYTES` | **deprecated**: the old name of the bound, now `DEFAULT_RESULT_BYTES` (16 KiB; it was 64 KiB). **Behaviour change (ADR 0090):** a result between 16 KiB and 64 KiB, whole before, is now kept and paged; a deployment that wants the old bound sets `McpPolicy::result_bytes(64 * 1024)` |
| `Endpoint::new(url, &SecretString, &McpPolicy)`, `list_tools()`, `call_tool(name, args)`, `call_tool_with(name, args, CallOptions)`, `CallOptions`, `EndpointError`, `RemoteTool` (with the tool's own `title` and `meta`), `RemoteResult` | one MCP endpoint a **message** announced, with a bearer token known only at run time, one connection per request: see *An endpoint a message announces* |

`Connect`, `Spawn` and `ListTools` are `ErrorClass::Transient` (the server may be up later); every other variant is
`Invalid` (the same files and policy never succeed).

**Breaking change: `Error::BearerBinding { server, why }` is a new variant of the closed enum `Error`** (it is not
`#[non_exhaustive]`, on purpose: a new refusal must fail to compile where it is not handled). A `match` on `Error` with no
wildcard arm stops compiling and needs one more arm (class `Invalid`, like every refusal of the files and the policy);
`Classify` and `Display` need no change. The rest of the change is additive: `CallBearer`, `McpPolicy::bearer_per_call`,
and a hand-written `Debug` for `McpPolicy` (the derived one printed the same settings; the new one adds the bindings).
`adam-assembly` is unchanged: the policy passes through `connect_mcp`, and its `Error::Mcp` already carries any
`adam_mcp::Error` as a source.

## A bearer per call

Some servers serve many accounts with one process, and the credential that fits a call depends on what the call is
about (the GitHub MCP server in `http` mode reads its token from each request's `Authorization`). A token fixed in
`mcp.json`, or read from the environment at startup, is the wrong shape for that. The **deployment** gives such a
server its bearer, one call at a time:

```rust
use std::sync::Arc;
use adam_mcp::{CallBearer, McpPolicy};

struct Router { /* the deployment's credentials */ }

#[async_trait::async_trait]
impl CallBearer for Router {
    async fn for_listing(&self) -> Result<SecretString, ToolError> { /* a placeholder of the right shape */ }
    async fn for_call(&self, tool: &str, arguments: &Map<String, Value>) -> Result<SecretString, ToolError> {
        /* choose by what the call is about (`tool` is the name on the server, `arguments` the model's) */
    }
}

let policy = McpPolicy::default()
    .bearer_per_call("github", "http://127.0.0.1:8082", Arc::new(Router { /* .. */ }));
```

The deployment binds a **name and an origin** (of the URL you give, only scheme, host and port count): the files say
which servers exist, the deployment says whose credential each one gets. For the server of that name,
`McpServers::connect`:

* **refuses a file that points it at another origin**, or that gives it an `Authorization` header of its own (any
  spelling of the name, even one whose `${VAR}` is not set): `Error::BearerBinding { server, why }`, class `Invalid`,
  before any request and before the bearer is asked. A credential the deployment did not choose is never sent beside, or
  instead of, the one it did. Other headers are kept and sent with the bearer.
* **lists the tools with `for_listing`**, on a connection that is closed again. A server that checks the *form* of a token
  and not its owner accepts a placeholder of the right shape; if the listing needs a real one, the bearer gives it. A
  permanent error of `for_listing` is `BearerBinding`, a transient one is `ListTools` (class `Transient`, like any
  server that cannot be listed yet).
* **dials again for every call**, as `Endpoint` does: `for_call(tool, arguments)` first, then `initialize`
  (`Authorization: Bearer <token>`), the `tools/call`, close. Nothing is kept between calls, so no session outlives the
  token it was made with; the price is an `initialize` and a close per call (a loopback round trip each, for a sidecar).
* **leaves a `stdio` server of that name alone**, with a `warn!` saying it gets no bearer: a process has no origin to send
  one to, and a folder written before the binding existed keeps working (what it had in `env` it still has).

```mermaid
sequenceDiagram
    participant L as LlmAgent (journaled step tool:CALL_ID)
    participant T as McpTool
    participant B as CallBearer (the deployment)
    participant S as MCP server (http, at the bound origin)
    L->>T: call(ctx, args)
    T->>B: for_call(tool on the server, arguments)
    alt Permanent
        B-->>T: ToolError::Permanent(why)
        T-->>L: error result "the call to `x` was not sent: why" (nothing was sent)
    else Transient
        B-->>T: ToolError::Transient(why)
        T-->>L: Err(Transient): the runtime retries the step (nothing was sent)
    else a token
        B-->>T: token
        T->>S: initialize (Authorization: Bearer token), within connect_timeout
        S-->>T: initialized
        T->>S: tools/call, within call_timeout and ctx.cancelled()
        S-->>T: result
        T->>S: close
        T-->>L: ToolOutput scrubbed of the token, Bearer token and every expanded value
    end
```

```mermaid
stateDiagram-v2
    [*] --> Checked: connect (URL at the bound origin, no Authorization header in the file)
    Checked --> Refused: another origin, or an Authorization header
    Checked --> Listed: for_listing, one connection, tools/list, closed
    Listed --> Calling: a call
    Calling --> Listed: the result, or an error result (the connection is closed either way)
    Listed --> Closed: shutdown
    Closed --> [*]: later calls are error results
```

* **What `for_call` decides.** `ToolError::Permanent(why)` is an **error result** for the model, `the call to
  `<server>__<tool>` was not sent: <why>`, and **nothing is sent** (say what the model can do about it).
  `ToolError::Transient(why)` is **returned as it is**: the run's step fails transiently and the runtime retries it, which
  cannot repeat a call because nothing reached the server. This is the one `Transient` this crate produces; a failure of
  the server's own is still never one (see *A call*). Any other `ToolError` is returned as it is, nothing sent. A token
  that is empty or cannot be a header value is an error result, without being shown.
* **The token is a secret of that call**: registered with the redactor of its connection, alone and as `Bearer <token>`,
  so no tool result, no error (a failed dial included) and no log line of this crate carries it (the tests read the logs at
  `TRACE`). `Debug` of the policy names a binding by server and origin and never a bearer.
* **A failed dial** (the server refused the token, was down) is an error result `the call to `x` was not made: <the
  connection error, scrubbed>`; nothing of the call was sent.
* **At-least-once still holds** for what was sent: a replay of a committed step returns the recorded result and asks the
  bearer for nothing; a step that failed before it committed asks again and may call the server again.
* **`shutdown()`** makes later calls of a bound server error results, as for a kept one; a call in flight finishes on its
  own connection.
* **Many calls at once** each get their own connection and ask the bearer concurrently: the bearer is shared and must
  serialise what needs it (a cache of minted tokens, say).

## An endpoint a message announces

The servers of an `mcp.json` are known when the process starts, connected once and kept. The per-thread tool
endpoint of the orchestration layer is not: a **message** carries its URL and a short-lived token, it exists for one
conversation, and the replica that steps the next turn may not be the one that read the message. `Endpoint` is the
client for that: it opens a connection for each request (initialize, the request, close), keeps nothing, and sends
the token as `Authorization: Bearer` on every request of the connection. The server is expected to be stateless
(*verified 2026-10-01* against rmcp 3.5's own server over a `NeverSessionManager`, mounted with `route_service` on a
parametrised path, in `tests/endpoint.rs`).

```mermaid
sequenceDiagram
    participant C as caller
    participant E as Endpoint
    participant S as MCP endpoint (stateless)
    C->>E: list_tools(), or call_tool(name, args)
    E->>S: initialize (Authorization: Bearer token)
    S-->>E: initialized
    E->>S: tools/list, or tools/call
    S-->>E: the tools, or the result (isError, text, structuredContent)
    E->>S: close
    E-->>C: RemoteTool list, or RemoteResult, or an EndpointError with the token scrubbed
```

```mermaid
stateDiagram-v2
    [*] --> Made: Endpoint new (URL checked under the policy)
    Made --> Refused: plain http to another machine, credentials in the URL, a token that is no header value
    Made --> Connecting: a request
    Connecting --> Answered: initialized, the request answered
    Connecting --> Unauthorized: HTTP 401 or 403
    Connecting --> TimedOut: no answer within the connect or call timeout
    Connecting --> Failed: the connection or the exchange failed
    Answered --> [*]: closed
```

The URL goes through the same rules as a remote server's (https, or plain `http` only to this machine unless
`McpPolicy::allow_insecure`; no credentials in it), and the token is registered with the redactor: **no error and no
result text carries it**, and `Debug` shows the URL without its query. The call has no retry and no idempotency key,
as for any MCP call; a tool that ran and failed is a `RemoteResult` with `is_error`, and a protocol error (an unknown
tool) is `EndpointError::Rejected`. A 401 or 403 is told apart from other failures by the status wording the transport
reports (`401 Unauthorized`, `Auth required`, ...; the SDK gives no status code in a type), never by a bare number: the
text carries the URL, whose port or path may hold `401`. `adam-ui`'s thread-tools client is its user.

**A call with its own time and `_meta`.** `call_tool_with(name, args, CallOptions::new().timeout(d).meta(key, value))`
waits `d` for the answer instead of the policy's `call_timeout` (the caller decides and caps it: the endpoint adds no
limit of its own; `EndpointError::Timeout` names the time of that call) and sends `value` under `key` in the request's
`_meta`. The thread-tools client sends `_meta["thread-tools/v1"] = {callId, parentStepId?}` and waits as long as the
listed tool's own `_meta["thread-tools/v1"].timeoutSecs` says (`RemoteTool::meta` is the tool's `_meta` as listed), capped
by `McpPolicy::thread_tools_max_call` (`THREAD_TOOLS_MAX_CALL_SECS`, 3600 s). A plain `call_tool` is a call with neither.

## Uploads (`uploads/v1`, the agent's side)

`Uploader` asks the thread-tools endpoint for a slot (`tools/call request_upload {filename, mediaType, size,
sha256}`, over an [`Endpoint`](#an-endpoint-a-message-announces)), `PUT`s the bytes to the returned `url` with
exactly the returned signed `headers`, and returns `Uploaded {upload_id, expires_at}`. The contract is
`docs/api/uploads-v1.md` of another-agentic-system, sections 1 to 6.

| Item | What |
|---|---|
| `UploadRequest::for_bytes(name, type, &bytes)` | computes the size and the lower-case SHA-256 the slot is keyed by |
| `Uploader::new(&McpPolicy)` | the slot's URL follows the policy (https, or `http` to this machine unless `allow_insecure`); `put_timeout` (default 15 min) |
| `request` / `put` / `upload` | the slot alone, the `PUT` alone, or both; `put` refuses bytes that are not the request's size and hash before anything leaves |
| `UploadError` | `Refused {code, message}` (`too_large`, `over_limit`, `not_activated`, ... or `unknown`), `Endpoint`, `BadSlot`, `BytesMismatch`, `PutRejected(status)`, `PutFailed` |

* **A refusal is an error, never an inline fallback.** Nothing here retries, asks twice, or sends the bytes anywhere
  but the one signed `PUT` (no redirect is followed; no credential of ours goes to the bucket).
* **The URL and the signed headers are the bucket's only credential.** `UploadSlot`'s `Debug` shows neither, no
  error this module returns carries them (the HTTP client's error is stripped of its URL and scrubbed), and this
  crate logs neither. A test captures every log line at `TRACE` and looks for the signature, the query, the checksum
  and the path. **One exception, outside this crate: `rmcp` logs each tool result it receives at `debug`, and the
  slot is one. Filter the `rmcp` log target out of any log that leaves the process**, as for `allow_url_secrets`.
* **Not here:** the artifact that names the `uploadId`, the inline threshold that decides when to ask and the
  activation check are the callers'. The first caller is the coder's `share_file`, through `adam_ui::Ui::upload`
  (`bin/adam-coder/README.md`, "Sharing a file"); the end-to-end through the orchestrator and the parity cells are not built.
* Tests: `tests/upload.rs` (a fake thread-tools endpoint and a WireMock bucket). The testkit's
  `ThreadToolsServer::set_structured_answer` answers a tool with a fixed JSON body.

## What `mcp.json` means here

* **`type: http` and `type: streamable-http`** are the streamable HTTP transport. **`type: sse` is refused**
  (`Error::SseUnsupported`): the specification deprecates HTTP+SSE and `rmcp` removed it (see the facts below).
* **A server with `command`** is a child process over stdio, and only with `McpPolicy::allow_stdio(true)`:
  otherwise `Error::StdioNotAllowed`, before anything is started. Every server of the file is checked before the
  first is started, so a refusal never leaves a process behind. The child gets `PATH`, `HOME`, `LANG` and `TMPDIR`
  (on Windows `SystemRoot`, `TEMP` and `USERPROFILE`) and the `env` the file declares, and **nothing else**,
  unless `inherit_env(true)`; it is killed when its connection is dropped (`kill_on_drop`, and again by `rmcp`),
  including when the servers are dropped outside a runtime or after the runtime is gone (both are tests; in the
  second case the killed child stays a zombie until the process exits or a runtime reaps it).
* **`${VAR}` and `${VAR:-default}`** are expanded once, in `connect`, in the command, arguments, `env` values,
  header values and (only with `McpPolicy::allow_url_secrets(true)`, see *Security*) the URL, from the `Env` and
  then its source (the process environment unless `Env::source` says otherwise); the default stands for a variable that
  is unset **or empty** (POSIX `:-`), or refused by the source; a name the source refuses, with no default, is
  `Error::Var` with `VarProblem::Refused` (**a new variant of a closed enum**). The source decides what `${VAR}`
  reads, not what a stdio child inherits: with `inherit_env(true)` the child still gets this process's whole
  environment, so a host that gives `NoSecrets` keeps `inherit_env` off; a variable without a default that is unset is `Error::Var`, naming the
  variable and never a value; a set-but-empty one expands to nothing, as in a shell, **except in a header**: a `${VAR}` with no default in a header value whose variable is empty is `Error::Var` with `VarProblem::Empty` (`Authorization: Bearer ` with the token gone is a mistake, not a header; write `${VAR:-x}` for a header that may be empty). The grammar is
  [`adam_agent_fs::split_env_references`](../adam-agent-fs/README.md), the same function `McpConfig::env_references`
  is built on, so the build and the run cannot disagree about what a reference is (a property test checks it).
  A `${` that does not form a reference stays literal.
* **The URL** is https, or http to `localhost`, `*.localhost` and loopback addresses unless
  `McpPolicy::allow_insecure(true)`; a user name or password in it is always refused; **a `${VAR}` anywhere in it
  (a key in the query, a token in the path, the whole URL from a variable, even one with a default) is refused
  with `Error::UrlSecret` unless `McpPolicy::allow_url_secrets(true)`**, before any request; errors show it
  without userinfo, query and fragment, and with every value a variable put into it replaced by `[redacted: secret removed, do not reuse]`
  (so, with the opt-in, a secret in the path or the host is not shown either). The rules are those of remote subagents (`a2a:`), whose helpers were copied (with a
  comment saying where from) rather than shared, because the two crates do not depend on each other.
* **Headers** are sent on every request, values marked sensitive (on a server the deployment bound to a bearer per call,
  never an `Authorization` header: see *A bearer per call*). A header the transport owns
  (`Accept`, `Mcp-Session-Id`, `Last-Event-ID`: *verified 2026-09-29*, `RESERVED_HEADERS` in the `rmcp` source) is
  refused by `rmcp` when the first request is made, which is a startup error (`Error::Connect`).
* **`optional: true`** (an adam extension, on a `command` or a `url` server) lets a third party be down without taking the
  process with it: an optional server whose `${VAR}` has no value (unset, or empty in a header), that cannot be dialled or
  initialized or refuses its credential (`Connect`), cannot be listed (`ListTools`), or whose allow-list names a tool it
  lacks (`UnknownTool`) is **skipped with a `warn!`** (`the optional MCP server is skipped`, with the server and the
  reason, never a value) and the other servers connect without it; its tools do not exist, so a `tools:` entry of the
  agent that names one fails at `bind`. **Only what a later start can mend is skipped**: a mistake in the file or the
  policy (`type: sse`, a refused URL or header, a local process the policy does not allow, a command that does not exist
  (`Spawn`), a server name the model cannot be shown (`Name`), a binding) is an error even for an optional server. Without
  `optional` (or `optional: false`) a server that is down is `Connect` (transient: exit 69 in the binaries), as before.
  Tests: `tests/http.rs` (`an_optional_server_*`, `a_required_server_that_is_down_*`).
* **`tools:`** (an adam extension) is an allow-list: exactly the listed tools, in the list's order; a listed tool the
  server lacks is `Error::UnknownTool` at startup (fail closed). Without it every tool is kept whose
  `<server>__<tool>` fits `^[A-Za-z0-9_-]{1,64}$`; the others are skipped with a `warn!` (a server cannot break
  startup by having a tool called `a.b`).
* **`files: true`** (an adam extension, on a `command` or a `url` server) shares the images, audio clips and blobs of
  the server's results with the person as files of the run, instead of describing them to the model: see
  [Files](#files-files-true). Without it (or with `files: false`) nothing of a file is kept (fail closed).
* **`timeoutSecs`, `connectTimeoutSecs`** (adam extensions, whole seconds from 1; `adam-agent-fs` refuses 0, a negative or a fraction when the file is loaded) are the server's own call and connection timeouts, in place of the policy's. **The deployment caps the effective value** with `McpPolicy::max_call` (default 15 minutes): the file's key, and the policy's default of a server that says nothing, are lowered to the cap, with one `warn!` per key naming the server, at `connect`, and a value the file asks for is at least one second. A bearer-per-call server gets the same resolved values. **One deadline**, the connect timeout, covers opening a connection: the dial, `initialize`, `tools/list` and `prompts/list`; a server that lists its tools in time and hangs on its prompts is connected with no prompts and a warning, and one that lists no tools in time is a server that did not connect. `McpTool::time_limit` is the server's `timeoutSecs` + `connectTimeoutSecs` + 10 s, so the agent's limit follows by itself. Tests: `tests/server_settings.rs` (`per_server_timeout_bounds_slow_server`, `time_limit_follows_server_timeout`, `timeout_capped_by_deployment`, `a_cap_below_the_defaults_lowers_the_defaults_of_a_server_that_asks_for_nothing`, `opening_a_connection_has_one_deadline_for_the_dial_and_both_listings`, and the unit tests of `timeouts` in `servers.rs`).
* **`parallel`** (an adam extension, on unless `false`). MCP tools now run at the same time by default; a server with a session (a browser, a cursor, a file being written then read) needs `"parallel": false` in mcp.json before you take this revision. An `McpTool` declares `ToolAccess::Independent` (it shares nothing with the turn's other calls, so the calls of a reply run at the same time, up to the agent's limit); `false` on the server makes it `Alone`. A tool whose result carries files (`files: true`) takes their bytes from the room the turn's calls share the moment it has them (`ToolCtx::spend_files_of`, a compare-and-swap): of two calls that run together, a file that no longer fits is dropped with the loop's "Not shared" line instead of being journaled. Its schema is the server's (`Tool::schema_is_foreign`): a property the server calls `after_previous` is kept and passed through. Test: `tests/server_settings.rs` (`mcp_tools_are_independent_unless_the_server_says_parallel_false`).
* **`instructions`, `prompts`** (adam extensions, on unless `false`): see *Server instructions* and *Prompts as commands* below.
* **`when`** (an adam extension) is **not this crate's**: the file is parsed by `adam-agent-fs`
  ([`McpWhen`](../adam-agent-fs/README.md)) and `adam-assembly`'s `Groups` decides which group a run loads,
  withholding the tools of the others and giving their instructions to the first prompt (a task-loaded group) or
  to the load's result (an explicit one). `connect` still connects and lists
  every server of the file, so a server that a run never loads costs its connection and its listing, not its
  tools. See [agent files](../../docs/reference/agent-files.md#a-server-loaded-only-when-the-task-asks-when).
* **Names say whose tool it is.** A server name has no `__` and does not end in `_` (`Error::Name`, also in
  `adam-agent-fs`); a server named `load` is refused (`Error::ReservedServerName`), because `load` is reserved for
  the group loaders and its tools would be named `load__<tool>`; a tool whose full name starts with `load__` is
  left out with a warning (`tool_fits`); and a tool name does not start with `_` (an error in an allow-list, skipped with a warning
  without one): otherwise `a` + `_x` and `a_` + `x` would both be `a___x`, `linear__*` would also select the
  tools of a server `linear_`, and the first `__` would not end the server's name.
* **What the model sees.** The description is the server's, else its title, else `` `<tool>` from the MCP server
  `<server>`. ``, cut at 8 KiB; the parameters are the server's `inputSchema` as it is, with `"type": "object"` added
  when the server left it out.
* **What the person sees.** The tool's `title`, when the server gave one (trimmed, not blank), is the **label of its
  step** (`Tool::step_style`: `Search the web`, not `search__web_search`), so that a screen's step list reads as words
  ([ADR 0011](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0011-a-tool-calls-step-carries-its-input-and-output.md)); without one the step is
  labelled with the name the model knows. The model never sees the title as a name: it is only the description's fallback,
  as above.

## Files (`files: true`)

A tool can answer with a picture or a document: a headless browser's screenshot is an image block, its PDF an embedded
blob resource. A model reads neither, and the person never saw them. A server whose entry in `mcp.json` says
`"files": true` hands them to the person instead: each becomes a **file artifact of the run**, the one
`adam_runtime::Artifact::file` makes and the coder's `share_file` returns, which the A2A server serves as one `raw` part
with `mediaType` and `filename` ([ADR 0012](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0012-files-as-a2a-artifacts.md),
[ADR 0033](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0033-files-from-mcp-results-are-shared-files.md)). `src/tool.rs` (`map_result`, `Sharing`), on
`adam_runtime::ReceivedFiles`, the rule a remote subagent's files follow too.

```mermaid
sequenceDiagram
    participant L as LlmAgent (journaled step tool:CALL_ID)
    participant T as McpTool (a server with files: true)
    participant S as MCP server
    participant R as Runtime and A2A server
    L->>T: call(ctx with files_left, args)
    T->>S: tools/call
    S-->>T: content: text, an image block, a blob resource
    Note over T: every cap checked on the base64's length (4 MiB a file, 16 a result, files_left in all),<br/>then decoded, the declared type checked against the bytes, named by the tool and a hash, a text file scrubbed
    T-->>L: ToolOutput: one line per file, the files as artifacts
    Note over L: the result is journaled in tool:CALL_ID, then output_message checks the run's 6 MiB again
    L->>R: RunEvent::Artifact, kept in the run's view
    R-->>R: an A2A artifact: one raw part with mediaType and filename
```

```mermaid
stateDiagram-v2
    [*] --> Block: an image, an audio clip or a blob in a result
    Block --> Described: its server has no files true
    Block --> Refused: past the 16th file, over 4 MiB, over what the run may still share, or not base64
    Block --> Shared: a file artifact of the result
    Shared --> Journaled: the result, files and all, in the step tool:CALL_ID
    Journaled --> Kept: output_message, within the run's 6 MiB
    Kept --> [*]: emitted, kept in the run's view, served over A2A
    Refused --> [*]: a line that says why, the result an error result
    Described --> [*]: a line, no byte kept
```

* **What is a file**: an image block, an audio block, and an embedded resource with a `blob`; their bytes are the
  block's base64 (standard alphabet, padded or not, line breaks ignored). Text, a text resource and a resource link
  stay text.
* **Its name** is the tool's name on the server, the first 8 hexadecimal digits of the SHA-256 of its bytes, and the
  extension of its media type: `browser_screenshot-3fa2c19b.png`, `browser_pdf-9d04e1a7.pdf` (`bin` for a type the table
  does not know). The artifact's name is the same. Two screenshots of a run never share a name (the inline image of
  the second never shows the first), and a replay names a file as it did.
* **Its media type** is the one the server declared, checked against the bytes by `adam_runtime::checked_media_type`,
  the rule the coder's `share_file` uses: a declared PNG, JPEG, GIF, WebP or SVG must be that image by its bytes,
  bytes that are an image declared as something else disagree, and both are `application/octet-stream`; a declared
  type the rule cannot check (`application/pdf`) stands.
* **What the model reads**: in place of the block, one line,
  `Shared browser_screenshot-3fa2c19b.png (84.0 KiB, image/png). To show it in your answer, write ![description](browser_screenshot-3fa2c19b.png). To use it as the picture of an `ask_user` option, pass image {sha256: "<64 hex digits>", alt}. In a `show` block, an `Image` names it: {component: "Image", artifact: "<64 hex digits>", alt}.`
  (`Artifact::shared_line`, the line the coder's `share_file` gives too; a file that is not an
  image gets the first sentence only, an image also says its SHA-256 for an `ask_user` option's picture and for a `show` `Image` block, and the name is put in `<...>` when a bare Markdown link cannot hold it). Test: `mcp_image_line_has_sha256`. The bytes
  are in the artifact only: never in the history, the step's output or the context window.
* **Scrubbed**: a file that is valid UTF-8 has the values the server's redactor knows taken out, like the text of the
  result; a file that is not text is left as it is.
* **Bounded, before anything is decoded.** A file over **4 MiB** (`MAX_ARTIFACT_FILE_BYTES`), every file after the
  first **16** of one result, and a file over **what the run may still share** (`ToolCtx::files_left`: 6 MiB,
  `MAX_RUN_FILE_BYTES`, less what the run kept) are refused on the length of their base64 (whitespace left out), and a
  text that does not decode is refused too: the line says why (`Not shared: a file (image/png) of 4194305 bytes is over
  the limit ...: ask for a smaller one, or tell the person it is too big to share.`) and the result is an **error
  result**, since the person did not get what the call made. The budget matters because the whole result is
  journaled (`tool:CALL_ID`) before the agent loop applies its own run cap in `output_message`: without it one result
  of three 4 MiB images would be a 16 MiB journal entry, over MongoDB's document.
* **A subagent's files stay on the subagent's run**, as for `share_file`: the call is the subagent's, so the artifact
  and its budget are its run's, and only the subagent's text reaches the parent (and the person).
* **At-least-once** as any call: the files are part of the journaled result, so a replay re-emits the same artifacts
  and never calls the server again.
* **Untrusted content.** What a server says of a file is not believed: its type is checked against the bytes and its
  name is made here. The bytes are still the server's: a client serves them as an attachment or sanitizes them (a
  claimed `text/html`, an SVG), as the orchestration layer does.
* `files` is the file's, not the deployment's: it decides what becomes of a server's answers, never what a server may
  be. A deployment that adds servers with `ADAM_EXTRA_MCP_FILE` writes it there.

## Pictures for the model

With `MODEL_INPUT_MODALITIES=text,image` **and** `mcp` in `MODEL_IMAGE_SOURCES` (off by default: a server's call can carry credentials that were expanded into it, and an image is not scrubbed) an `Image` block of a result is offered to the model: `keep_image` admits it under the run's limits (`MODEL_IMAGE_*`), it rides on the result (`ToolOutput::images`) and the text says `[image shown to you after this result: ...]` or the stand-in line. It is read from the result before the text is made, so nothing changes for a model that cannot see: `[image not included: image/png]` as ever. With `files: true` the image is also shared as a file, as above, and both lines name the same SHA-256; the run keeps the bytes once by that hash. Over 4 MiB (read from the length of the base64, before anything is decoded) or not base64 is a line, never an error; the media type the server declared is cut to the characters of a media type (at most 64) before a line quotes it.

## Server instructions

A server may say how to use it when it initializes (`InitializeResult.instructions`). `McpServers::instructions()` gives
that text for every server of the file as **one string** to append to the agent's instructions, once, when the agent is
bound (`adam-assembly` does it in `bind`): never per turn, so the system prompt of two model calls is the same bytes and
the cached prefix holds (the likely mistake, a `ToolSource` that adds it per turn, is not made here).

`McpServers::instructions_by_server()` gives the same sections one by one (the server's name and the section, heading
included, in the order of the names, for the servers that said anything): a host that loads a server's tools only
sometimes (`when`) appends the sections of the servers a run loads, with the same 8 KiB bound, and appends nothing
for the others. The sections of the servers that fit, joined, are exactly `instructions()`; a test holds the two
equal.

* A heading per server, in the order of the server names: `## Instructions of the MCP server <name> (text from the server,
  not the person)`, then the text.
* Each text is **stripped first** of control and format characters (a newline and a tab stay; the rule is
  `adam_agent_fs::is_format_or_control`), **then scrubbed**, whole, of the values `${VAR}` put into the file (a secret
  with a zero-width character inside it is whole again, and found), trimmed, written **as a Markdown blockquote** (every
  line starts with `> `, an empty one is `>`: the text cannot make a heading, so it cannot pass as the agent's own
  sections) and cut at **2 KiB**, quote marks counted, on a character boundary, with a `warn!` that names the server and
  the two sizes. All servers together are cut at **8 KiB**, headings counted: the first server that would pass it, and
  those after, are left out with a `warn!`.
* `"instructions": false` on a server leaves its text out. A server with a bearer per call has no session kept, and gives
  none. A server that is not connected (an optional one that was skipped) contributes nothing, and the text does not change
  later in the process.
* Tests: `instructions_bounded_and_scrubbed`, `instructions_false_omits`, `instructions_come_in_server_name_order_and_all_together_are_bounded`
  (`tests/server_settings.rs`), `instructions_appended_stable` (`adam-assembly/tests/mcp.rs`: two model calls, the same system bytes).

## Prompts as commands

A server that has the `prompts` capability is asked for `prompts/list` once, when it is connected (within the connect
timeout; a failure is a warning and no prompt, never a startup error). `McpServers::prompt_commands()` gives each prompt
as a `PromptCommand` named `<server>__<prompt>`, in the order of the server names and then of the prompt names (not capped here: the 50 commands an agent serves, the folder's first, are `adam-service`'s to apply); a prompt whose name is not `a-z0-9_-` (the rule of a
command's file name, so a server whose name has an upper-case letter serves no prompt) is left out with a warning. `description()` is the prompt's description (its title, else a fixed
sentence), cleaned of control and format characters and cut at 200 characters; `argument_hint()` is made of the declared
arguments (`<topic> [style]`).

`expand_text(text)` takes what the person typed after the name: the first words (whitespace, double quotes respected)
are the declared arguments in order and **the last declared argument takes the rest of the line** (a prompt with none
refuses any text). `expand(&arguments)` maps given positional arguments in order. Either calls `prompts/get`
(`get_prompt_once`: an `input_required` answer is `Invalid`, as for a tool) and takes only **text messages of the
user**: an assistant message, an image, audio or a resource is `PromptError::Invalid`, like a missing required argument,
any argument beyond those declared, or a server that refuses the prompt. The whole expansion, a redial of a lost session
included, is bounded by the smaller of `timeoutSecs` and 30 s; a connection that is gone or does not answer is
`PromptError::Unavailable` (and a failed session is dropped, so the next call reconnects). The text is stripped of
control and format characters, then scrubbed of the file's expanded values, and starts with one line,
`(the prompt <prompt> of the MCP server <server>, with the person's arguments)`, then a blank line. `adam-service` adds the commands to the backend, which stores the text like a template's
expansion, so a replay never asks again. `"prompts": false` on a server serves none of its prompts.
Tests: `prompt_becomes_command`, `a_prompt_that_is_not_text_of_the_user_is_invalid_params`,
`prompts_false_serves_none_and_a_server_that_is_down_is_unavailable`,
`the_last_declared_argument_takes_the_rest_of_what_the_person_typed`, `a_prompt_that_never_answers_is_unavailable_after_the_call_timeout_not_the_connect_one`, `a_redial_that_hangs_is_inside_the_expansions_bound`.

## Startup

```mermaid
sequenceDiagram
    participant A as caller
    participant X as expand and check (no I/O)
    participant S as MCP server
    A->>X: McpConfig, Env, McpPolicy
    Note over X: for every server, in name order: sse refused, stdio only when allowed,<br/>a ${VAR} in a url refused (unless opted in), ${VAR} expanded (a missing one is an error),<br/>URL and headers checked
    loop each server, in name order
        X->>S: start the process or dial, initialize (one deadline, connect_timeout, for this and both listings)
        S-->>X: initialized
        X->>S: tools/list, every page
        S-->>X: tools
        Note over X: the allow-list keeps the listed tools in its order (a missing one is an error),<br/>without one, names that do not fit are skipped with a warning
    end
    X-->>A: McpServers, whose tools() are server__tool
```

## A call

```mermaid
sequenceDiagram
    participant L as LlmAgent (journaled step tool:CALL_ID)
    participant T as McpTool
    participant C as Connection
    participant S as MCP server
    L->>T: call(ctx, args)
    T->>C: peer()
    Note over C: session gone? one reconnect from the same recipe
    C-->>T: peer
    T->>S: tools/call, within call_timeout and ctx.cancelled()
    S-->>T: result
    T-->>L: ToolOutput: the content as text, scrubbed of expanded values, over result_bytes (16 KiB by default) it is kept and a first page within the bound and an output id are returned, isError kept (files: true: its files as artifacts)
    Note over L: the result is journaled, a replay returns it without calling again
```

```mermaid
stateDiagram-v2
    [*] --> Connecting: connect
    Connecting --> Ready: initialized, tools listed
    Connecting --> [*]: startup error (fail closed)
    Ready --> Broken: the transport closed, or died during a call
    Broken --> Ready: the next call, one reconnect from the same recipe
    Broken --> Broken: the reconnect failed (that call gets an error result)
    Ready --> Closed: shutdown
    Broken --> Closed: shutdown
    Closed --> [*]: dropped
```

* **The answer** is the content blocks joined by newlines: text as it is; an image or audio clip as
  `[image not included: image/png]`; an embedded text resource as its text, a blob as `[binary resource not
  included: <uri> (<type>)]`, a resource link as `[resource link: <uri>]`; anything the SDK adds later as
  `[unsupported content not included]`. On a server with `files: true`, an image, an audio clip and a blob are
  shared instead, each a line `Shared <file> (<size>, <type>).`, which says how to show an image inline ([Files](#files-files-true)). No content falls back to `structuredContent` as JSON, then to `(the tool
  returned no content)`. It is **scrubbed of every value a `${VAR}` put into the server's text** (`[redacted: secret removed, do not reuse]`;
  success text and `isError` text alike). `isError: true` is an error
  *result* (the model reads it and the run goes on).
* **A text over the result bound is kept and paged, never cut silently** ([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md), the owner's answer). The bound is `McpPolicy::result_bytes`: 16 KiB by default, the coder's `CHECK_OUTPUT_TAIL_BYTES` ([ADR 0090](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0090-a-tool-result-is-bounded-when-it-is-made-and-a-command-that-succeeds-says-so.md): one bound for every tool; it was 64 KiB). After the scrub, a successful text over it is kept by `adam_llm_agent::keep_long_within` and the model is shown `[kept as o-...: N lines; read_output {"id":"o-..."} reads it]`, a first page and the page's last line, **all of it within the bound** (as many lines as fit, at most 2,000 lines or 50 KiB, and always one: a line is folded at 2,000 characters), `[more: N lines left; next page: offset=K]`; it reads the rest with `read_output` (the tool [`adam-assembly`](../adam-assembly/README.md) adds to every agent whose tools include an MCP tool, and the coder has). Where it is kept: **in a `KeptStore` of the agent's state when there is one (the coder: files on its workspace volume, scrubbed with its own secrets too), otherwise in the run's durable state, 4 MiB for the run** (what an agent that is only a folder gets); a result that would go over that room is **not kept**: the first page and `[not kept: a run keeps at most 4 MiB of long results here, ...; the rest is lost]`. At most 16 MiB of a text is kept (the first page says `only the first N of M bytes are kept` and the last line of the kept text says the same); the text is scrubbed whole, and a text over 16 MiB and 64 KiB is given to the keeper as that first part with the count of what is left out (`keep_long_cut`): the keeper, which scrubs with secrets of its own that the server's redactor does not know, cuts the end of such a part back at a place no secret straddles (`scrub_open_end`), so no first half of a secret is kept at the cut. A caller with no keeper (`Endpoint`, the one-shot calls) still gets the text cut there with the `[cut here: ...]` note. **Structured content** (no text blocks) over the bound is serialised pretty-printed, so that it pages by lines; under it, it stays compact. **An `isError` result is not kept**: it is cut at the bound with the `[cut here: ...]` note, as before. **Images, audio and blobs** are not paged and nothing changed for them: described (`[image not included: ...]`), or shared as files with `files: true`.
* **Every failure of a call is an error result, never a `ToolError`** (the one exception is the deployment's own
  bearer saying `Transient` before anything is sent: see *A bearer per call*). In particular a server's failure is never
  `ToolError::Transient`: an MCP call has no idempotency key, so a call that failed on the way may or may not have
  run, and retrying it is not this crate's decision. The result says "it may or may not have run on the MCP
  server; check before you repeat it". That covers a server that answered with a protocol error (its message,
  scrubbed), an `input_required` or task answer (not supported: nobody can answer), no answer within
  `call_timeout` ("may still be running"), a run cancelled meanwhile (the call is dropped at once), and a
  transport that closed (the connection is dropped, so that the next call starts it again).
* **At-least-once.** The call runs in the agent's journaled step, so a replay of a committed call returns the
  recorded result and does not call the server. A transition that fails before it commits (a crash, a lost lease,
  a later tool of the same turn returning `Transient`) runs again from its start and calls the server again.
  `adam-assembly`'s tests pin both cases.
* **Reconnection.** A session that is gone is replaced by the next call, once, from the same recipe (a stdio
  server is started again; a remote one is dialled and initialized again); calls wait for each other there, so a
  dead server is redialled once and not once per call. Tools are never listed again: what was discovered at
  startup is what the agent has, and a server that changes its tools is picked up at the next restart.
* **Lifetime.** The connections live as long as the `McpServers` or any tool made by `tools()` does. `shutdown()`
  closes them now (a child is asked to end, and killed after 3 s) and makes every later call an error result.

## Security

* **Secrets are `SecretString`s** (`Env`, the expanded command, arguments, environment and headers) and are never
  in a journal, state, event, `Debug`, error or tool result, nor in a log line **of this crate**. Every value a
  `${VAR}` put into a server's text is registered with a per-server redactor, **and so is the whole expanded
  text** (a `Bearer <token>` header, a URL with a key in its query), **and the forms of each value that a URL or
  JSON prints** (percent-encoded as a path or a query, form-encoded, JSON-escaped): every message that comes from
  the server, the transport or the SDK, every tool result (text and `isError` text: a server that echoes a
  credential it was given does not hand it to the model or the journal) and every line of a child's stderr goes
  through it (`[redacted: secret removed, do not reuse]`) before it is shown, logged or returned. A default written in the file
  (`${LEVEL:-info}`) is not registered: it is in the file already. A child's stderr is logged at `debug` under
  the target `adam_mcp::stderr`, a line at a time; a line over 4 KiB is dropped whole (a cut line could end in the
  first half of a secret the redactor no longer recognises).
* **A short secret is redacted too, and garbles what it matches.** A value of one or two characters is still
  registered (a short secret is still a secret), so every occurrence of those characters in a message or a tool
  result becomes `[redacted: secret removed, do not reuse]`, and a result can read strangely (`a t[redacted: secret removed, do not reuse]le`). The remedy is a real secret,
  not a weaker redactor.
* **Secrets go in headers, never in the URL.** *The SDK logs the URL it dials* (*verified 2026-09-29, found by
  running the tests*: `rmcp::transport::streamable_http_client` logs "fail to delete session ... for url (...)" at
  `ERROR` when the server is gone at shutdown, `rmcp::service` logs a failed request, and the HTTP client's errors
  repeat the URL), in its own log lines, which this crate's redactor cannot reach. So `connect` refuses a `${VAR}`
  anywhere in a `url` (`Error::UrlSecret`, naming the variable) before any request, unless the deployment opts in
  with `McpPolicy::allow_url_secrets(true)`. With the opt-in, the errors and results of this crate stay scrubbed,
  but **the `rmcp` log target (and `reqwest` and `hyper` at `debug` and below) must be filtered out of any log
  that leaves the process**; a proxy or the server's access log may keep the URL too. `Authorization: Bearer
  ${TOKEN}` is the shape that is tested to leave no trace (the test reads the logs at `TRACE`, which include
  `hyper` and `rmcp`); `sensitive_headers` marks each header value sensitive, so the transport's `Debug` shows
  `Sensitive` (a test). A test pins the leak path itself, so that a newer `rmcp` that stops logging URLs shows up
  as a failing test and not as a stale claim.
* **Secrets in `args` are visible to the machine.** The arguments of a child process are readable by every
  process of the host (`/proc/<pid>/cmdline`, `ps`); its environment is readable only by its owner
  (`/proc/<pid>/environ`). Give a stdio server its secrets in `env` (`"env": {"API_KEY": "${API_KEY}"}`), not as
  `${API_KEY}` in `args`. This crate does not tell them apart (a `${HOME}` in `args` is fine), so it does not
  warn.
* **Tool descriptions and answers are text the server controls.** They go into the model's context, so a server
  can try to steer the model. The mitigation is the allow-list: name the tools you want under `tools:` and nothing
  else reaches the model. Only text is passed on; no byte of an image or a blob reaches the context, and none is kept
  unless the server has `files: true`, which keeps them as files of the run (journaled with it, served to the A2A
  client) and still never puts them in the context.
* **Fail closed.** No local process unless the deployment says so, no plain http to other machines unless it says
  so, no redirects followed (they could carry the headers somewhere nobody named), a missing variable or a wrong
  token is a startup error.
* No `unsafe`.

## Facts about the SDK (instructions and prompts)

*Verified 2026-11-16* in `rmcp` 3.10.0 (`Cargo.lock`), read in the Cargo registry: `InitializeResult.instructions` is an
`Option<String>` (`src/model.rs`), and a client sees it as `ServerPeerInfo.instructions` through `Peer::peer_info()`, with
`capabilities.prompts` saying whether the server has prompts; `Peer::list_all_prompts` pages through `prompts/list`, and
`Peer::get_prompt_once` sends one `prompts/get` (`GetPromptResponse::Complete` or `InputRequired`) without the SDK's own
multi-round handling. A prompt message has a role (`Role::User` or `Role::Assistant`) and a `ContentBlock`.
**Unverified:** which protocol version the handshake negotiates. This crate sets none and takes what `rmcp` offers
(its `LATEST_WITH_INITIALIZE` was read as 2025-11-25 on 2026-11-14), and `InitializeResult.instructions` and
`prompts/get` are in the specification's earlier versions too; what each server answers was not checked per version.

## Facts about the SDK

*Verified 2026-09-29* from the crate itself (<https://static.crates.io/crates/rmcp/rmcp-3.5.0.crate>, read in the
Cargo registry), <https://docs.rs/rmcp/3.5.0> and <https://crates.io/api/v1/crates/rmcp>, unless a fact says it was
found by running the tests:

The workspace has required `rmcp` 3.9 or later since 2026-11-14 (`Cargo.lock`: 3.10.0), for RUSTSEC-2026-0457, 0461
and 0462. The facts below were read at 3.5.0 and not read again; this crate's tests pass on 3.10.0.

* `rmcp` 3.5.0, Apache-2.0, `rust-version` 1.88. Features used: `client`, `transport-child-process` and
  `transport-streamable-http-client-reqwest` with `default-features = false` (the `reqwest` feature is not used;
  the client is our own `reqwest::Client`, the workspace's 0.13). Its new dependencies are `process-wrap` 10.0.1
  (Apache-2.0 OR MIT), `sse-stream` 0.2.6 (MIT OR Apache-2.0), `pastey` 0.2.3 (MIT OR Apache-2.0), `nix` 0.31.3
  (MIT) and the Windows crates `process-wrap` needs there; `cargo deny check` passes.
* The SSE transport was removed in `rmcp` 0.11.0 (its CHANGELOG, PR #562) and the specification calls HTTP+SSE
  deprecated (<https://modelcontextprotocol.io/specification/2025-03-26/basic/transports>): so `type: sse` is
  refused.
* `serve` on a `ClientConfig` runs the legacy `initialize` handshake (`ClientLifecycleMode::Initialize`, the
  default), which every server speaks; the newer `server/discover` lifecycle is not used.
* `Peer::list_all_tools` pages through `tools/list`; `Peer::call_tool_once` sends one `tools/call` without the
  SDK's own multi-round handling of `input_required`, which is why that answer is reported and not driven.
  `CallToolResponse`, `ContentBlock`, `ResourceContents` and `ServiceError` are `#[non_exhaustive]`, so every
  `match` here has a wildcard arm, and an unknown block becomes `[unsupported content not included]`.
* The SDK logs the URL it dials (see *Security*): at `ERROR` ("fail to delete session"), and at `TRACE` for a failed
  request (*found by running the tests*, 2026-09-29).
* What a file looks like in a result (*verified 2026-10-09* in the specification's `schema/2025-06-18/schema.ts` and
  `schema/2025-11-25/schema.ts`, <https://github.com/modelcontextprotocol/modelcontextprotocol/tree/main/schema>):
  `ImageContent` and `AudioContent` have `data` ("base64-encoded", `@format byte`) and a required `mimeType`;
  `EmbeddedResource.resource` is `TextResourceContents` or `BlobResourceContents`, whose `blob` is "a base64-encoded
  string" and whose `mimeType` is optional ("if known"). `rmcp` 3.5 carries them as `ImageContent { data, mime_type }`,
  `AudioContent { data, mime_type }` and `ResourceContents::BlobResourceContents { uri, mime_type, blob }` (*verified
  2026-10-09* in the crate's `src/model/content.rs`).
* Custom headers go through `StreamableHttpClientTransportConfig::custom_headers`; `Authorization` is allowed
  there. Its `auth_header` field is not used: the config derives `Debug`, and a sensitive `HeaderValue` shows as
  `Sensitive` while a plain `String` would not. `reinit_on_expired_session` is turned **off**: the SDK would
  otherwise start a new session and send a request again behind our back; the reconnect here is ours.
* `TokioChildProcess` kills its child from `Drop` by spawning a task, which needs a runtime; the command is also
  `kill_on_drop`, and the tests drop the servers outside a runtime and after the runtime is gone (*found by
  running the tests*: the child is killed in both, but after the runtime is gone it is **left a zombie** (state
  `Z` in `/proc/<pid>/stat`) until the process exits or a runtime in it reaps orphans; so the tests count a zombie
  as dead, and read the state and not only whether `/proc/<pid>` exists).
* A test found (by running it) that scoped `tracing` subscribers (`set_default`) miss events when tests run in
  threads of one process, because a callsite caches whether anybody listens; the testkit's `LogCapture` installs one
  global subscriber and routes lines by thread instead.

## Tests

`cargo test -p adam-mcp` (unit tests, `tests/http.rs` and `tests/server_settings.rs`: timeouts, instructions and prompts) and `cargo test -p adam-mcp-testkit` (`tests/stdio.rs`,
which lives there because only the package that owns a binary gets `CARGO_BIN_EXE_*`). Both run against
[`adam-mcp-testkit`](../adam-mcp-testkit/README.md), a real MCP server; nothing sleeps for a fixed time (conditions
are polled with a deadline). Every test passes on its own in its own process (CI runs `cargo nextest`, one process
per test): none relies on another test's runtime to reap a process or to install a log subscriber.

* Unit, files (`src/tool.rs`): with `files` an image, a PDF blob and an audio clip are shared as artifacts named
  `<tool>-<hash>.<ext>` and lines, text, text resources and links stay text, and no byte reaches the text; two
  screenshots have two names and one has the same name twice; a "PNG" that is not one and a blob of no declared type
  follow the bytes; a file over 4 MiB, and one far over it that is not even base64 (refused on its length, never
  decoded), are lines and an error result while the next file is shared; three files of about 4 MiB share one, within
  the run's 6 MiB, and none with 1 KiB left; base64 without padding or with a line break is read and garbage is
  refused; one result shares 16 files; a text file is scrubbed, a binary one is not; a server's `isError` stays.
* Unit: expansion (the `Env` before the process environment, a source that refuses a name the process has, a source of
  the caller's asked for a name with no value and its value redacted, defaults for unset and empty, a missing variable names
  only itself, malformed references stay literal), the URL rules and that credentials are refused and never shown,
  `sse` and stdio refusals, the names (`server__tool`, unmappable names skipped, allow-list order), the schema
  pass-through, description fallbacks, the mapping of every content block, `isError`, a result over the bound kept and paged (`a_result_over_16_kib_is_kept_and_a_first_page_within_16_kib_returned`: 212,000 bytes shown within 16 KiB and read back page by page with no byte lost; `a_configured_bound_is_the_one_a_result_is_kept_and_shown_within`: 4 KiB and 40 KiB, and a 20 KiB result whole under 32 KiB and kept under 16; `the_result_bound_is_16_kib_unless_the_deployment_sets_one_and_never_under_its_floor`; `without_a_store_it_goes_to_the_state_under_its_budget`; `what_is_kept_is_as_scrubbed_as_what_is_shown`; an error result still cut; long structured content pretty-printed), the redactor
  (longest first; expanded values, the whole expanded text and their encoded forms, not defaults; a short value is
  kept), errors scrubbed of expanded values (also the URL an error prints, with the opt-in), results scrubbed
  before the cut (a value that straddles it), header values marked sensitive (`is_sensitive`, and the transport
  configuration's `Debug`), a `${VAR}` in a `url` refused unless the policy allows it, server and tool names that
  would collide (`a_`, `_x`), `Debug` without header values.
* `tests/http.rs`, `a_server_with_files_true_shares_its_images_and_blobs_as_files`: the testkit's `screenshot` and
  `pdf` become `screenshot-<hash>.png` and `pdf-<hash>.pdf` with the server's bytes, a `png` of 4 MiB and one byte is a line and
  an error result, and the same server without `files` describes the image and keeps nothing.
* `tests/http.rs`: list and call over streamable HTTP; servers connected in name order; the allow-list and a
  listed tool the server lacks; every kind of content and an error result; a big result kept and shown within the bound
  (`the_result_bound_the_policy_sets_is_the_one_a_result_is_shown_within`: 10,000 bytes whole under the default and kept
  under a bound of 4,096); arguments that are
  not an object and a server's protocol error as error results; the token sent on every request and in no log line
  (at `TRACE`), `Debug` or error; a wrong token fails startup without showing either token; a stopped server whose
  connection error repeats a `?key=${K}` URL, scrubbed (mutation-checked: with the redactor turned into the
  identity the test fails); a `${VAR}` in the URL refused before any request by default, connecting with the
  opt-in, and the SDK's own log line that repeats the URL (the documented leak); a missing variable fails before
  any request; `sse` and credentials in the URL refused before any request; a server down at startup;
  a server that stops mid-run (error result) and comes back (one reconnect, the tools not listed again); a server
  restarted between two calls (four POSTs exactly, counted by the testkit: no request is sent again after a `404`,
  which `reinit_on_expired_session(true)` would do and the test then fails); a slow
  call as an error result while the session stays usable; cancellation returning at once; shutdown.
* `tests/http.rs`, a bearer per call (`McpPolicy::bearer_per_call`; the testkit's `authorizations()` records the header of
  every request, so each phase is read off it): `listing_uses_the_listing_bearer` (every request of the listing carries it,
  one listing, the per-call bearer not asked), `a_per_call_bearer_is_sent_with_each_call` (each call's requests carry
  that call's token, the bearer is asked with the tool's name on the server and the model's arguments, one `initialize` per
  call, no token in any log at `TRACE` or `Debug`), `a_refused_bearer_is_the_tools_error_result_and_nothing_is_sent`
  (a permanent refusal, and an empty token: the server saw no request), `a_transient_bearer_failure_is_a_transient_tool_error`,
  `a_binding_to_another_origin_is_refused_at_connect` (another server, a binding that is no origin, and the same origin
  spelled with another path), `a_static_authorization_header_with_a_binding_is_refused` (three spellings, a variable that is
  not set, and the file's secret never shown; other headers kept), `the_per_call_bearer_is_scrubbed_from_results` (the token
  and `Bearer <token>` a server hands back; each call scrubbed of its own), a listing the server or the bearer refuses
  (`a_server_that_refuses_the_listing_bearer_fails_connect_without_showing_it`,
  `a_bearer_refused_for_listing_fails_connect_by_its_class`), and a server of another name left unbound, with `shutdown`
  closing a bound one. Every port in these tests is a started `TestHttpServer`, a listener; none holds a socket that is only
  bound, which a parallel test's server could share on CI (see vymalo/another-adam-rs#80). Unit tests
  in `src/policy.rs`: `Debug` without a token, and what an origin is (scheme, host, port; a default port is none).
* `tests/stdio.rs` (testkit), `a_stdio_server_of_the_bound_name_is_left_alone`: the bound name on a local process
  connects and works as before, the bearer is never asked, and the log says why.
* `tests/endpoint.rs`: against the testkit's fake thread-tools endpoint: listing and listing again after the tools
  change (one `initialize` per request), a call with its structured content and its text, a tool that failed (`isError`)
  and an unknown tool (`Rejected`), arguments reaching the tool, the token on every request and never shown, a token
  the endpoint does not accept (`Unauthorized`, nothing called), an endpoint that is down, a call that times out, plain
  `http` to another machine refused before anything is sent. Unit tests in `src/once.rs`: the URL policy, `Debug`, the
  listed tool's defaults, the wordings of a 401 and a 403, and a URL holding `401` that is not one.
* `tests/stdio.rs` (testkit): list and call over stdio; declared `env` expanded into the child (what the child
  reports comes back as `[redacted: secret removed, do not reuse]`, which also proves it holds the value); the child does not
  inherit the environment (`CARGO`) unless asked; stdio refused without the opt-in; a missing command; a child
  that exits mid-call (error result, then a new process); dropping the servers kills the child, also outside a
  runtime and after it; a later server failing kills the children already started; the child's stderr is logged
  without the expanded secret.
* `tests/wiremock_compose.rs` (gated by `ADAM_TEST_MOCK_GITHUB_MCP_URL`, the endpoint of the compose service
  `mock-github-mcp`; CI's compose job runs it): the WireMock stand-in for the GitHub MCP server's HTTP endpoint is a
  server this client can use. The bearer is written as the coder's dev `mcp.json` writes it; `McpServers::connect`
  lists the twelve tools the mock serves in order (the coder's eleven and the server's `get_me`), calls `list_branches` and `get_me`, and gets an error
  result for a tool the mock does not script; a tool the server lacks is a startup error; no bearer is a `401`, which
  fails startup (`Transient`). It skips itself without the variable. (The real server, over stdio, is exercised by
  the coder's `tests/binary.rs`.)
* Property test (`adam-agent-fs`): `split_env_references` and the scanner it replaced agree on any text, and the
  segments write back to the text.
