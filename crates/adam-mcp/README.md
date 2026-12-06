# adam-mcp

The servers of an agent's `mcp.json` as tools an [`LlmAgent`](../adam-llm-agent/README.md) can call. Slice S11
of the authoring layer ([`docs/reference/agent-files.md`](../../docs/reference/agent-files.md)); the wiring into an agent (whose tools
they are, and the checks at `bind`) is [`adam-assembly`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#mcp-tools-feature-mcp), behind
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
| `McpPolicy` | what the deployment decides: `allow_stdio` (default off), `allow_insecure` (off), `allow_url_secrets` (off: no `${VAR}` in a `url`; if on, filter the `rmcp` log target), `inherit_env` (off), `connect_timeout` (30 s), `call_timeout` (60 s; the agent's time limit for an MCP tool is `call_timeout` + `connect_timeout` + 10 s, 100 s by default, `Tool::time_limit`: a call that has to dial again, or dials for itself, is within the limit; a server's own `timeoutSecs` and `connectTimeoutSecs` replace both for it), `max_call` (900 s, `DEFAULT_MAX_CALL`: the most one server of an `mcp.json` is waited for, for a call and for a connection each, **whoever asked for the value**: a file's key, the `call_timeout` and `connect_timeout` defaults, or a value a host set in code; one lowered is a warning; never under 1 s; the `MCP_MAX_CALL_SECS` of the binaries), `thread_tools_max_call` (3600 s: the cap a caller puts on a call to the thread-tools endpoint), `result_bytes` (16 KiB, `DEFAULT_RESULT_BYTES`, never under `MIN_RESULT_BYTES`, 256: the most of a result the model reads **whole**; a longer text is kept and shown as a first page within it, see *A call*; the coder sets its `CHECK_OUTPUT_TAIL_BYTES`, so an MCP result and a command's output have one bound, ADR 0090), `trust_roots(ExtraRoots)` (none: certificates trusted for every `https` server and the thread-tools endpoint **beside** the default roots, the `MCP_CA_FILE` of the binaries; a private CA here means `https` in the cluster and `allow_insecure` stays off), `bearer_per_call(server, origin, Arc<dyn CallBearer>)` (a server name plus an origin bound to a bearer per call: see *A bearer per call*); `Debug` names the bindings (server and origin) and never a token |
| `CallBearer` | the deployment's trait: `for_listing()` and `for_call(tool, &arguments)`, each a `SecretString` or a `ToolError` |
| `Env` | values for `${VAR}`, taken before its source; held as secrets, `Debug` shows the names and the source's kind only. `Env::source(DynSecretSource)` replaces the source, the process environment (`adam_core::ProcessEnv`) by default; `adam_core::NoSecrets` refuses every name (ADR 0047) |
| `Error` | closed enum, every variant names the server and none carries a value from a variable: `Var`, `StdioNotAllowed`, `SseUnsupported`, `Url`, `UrlSecret` (names the variable), `Header`, `Name`, `Spawn`, `Connect`, `ListTools`, `UnknownTool`, `BearerBinding` (a bearer-per-call binding the file or the bearer does not fit) |
| `VarProblem`, `UrlProblem` | closed enums inside `Error::Var` and `Error::Url` |
| `ExtraRoots` (`from_pem`, `read(path)`, `len`), `RootsError`, `MAX_CA_FILE_BYTES` | the PEM bundle of `MCP_CA_FILE`, checked with the TLS backend when it is read (a file that cannot be read, is not PEM, holds no certificate or is over 1 MiB is an error at startup); `Debug` says how many. `tests/ca_file.rs` reaches a TLS server of a test CA with and without it (the fixtures are `adam-model-openai`'s) |
| `DEFAULT_RESULT_BYTES`, `MIN_RESULT_BYTES` | 16 KiB and 256 bytes: the default and the floor of `McpPolicy::result_bytes` (ADR 0090) |
| `MAX_RESULT_BYTES` | **deprecated**: the old name of the bound, now `DEFAULT_RESULT_BYTES` (16 KiB; it was 64 KiB). **Behaviour change (ADR 0090):** a result between 16 KiB and 64 KiB, whole before, is now kept and paged; a deployment that wants the old bound sets `McpPolicy::result_bytes(64 * 1024)` |
| `Endpoint::new(url, &SecretString, &McpPolicy)`, `list_tools()`, `call_tool(name, args)`, `call_tool_with(name, args, CallOptions)`, `CallOptions`, `EndpointError`, `RemoteTool` (with the tool's own `title` and `meta`), `RemoteResult` | one MCP endpoint a **message** announced, with a bearer token known only at run time, one connection per request: see *An endpoint a message announces* |
| `Endpoint::with_signer(Arc<dyn RequestSigner>)`, `RequestSigner`, `SigningInput`, `SignError`, `CallBearer::signer()` | every request of an HTTP connection (POST, the GET of a stream, the DELETE of a session) carries a `Request-Signature` over the origin as the audience, the method, the path, the query and the SHA-256 of the body (adam ADR 0108): the thread tools of the orchestration layer check it beside the token. The signing is the deployment's, over the agent's own leaf; with no signer nothing is sent; a signer that fails sends nothing. `McpPolicy::thread_tools_signer(signer)` sets it for the thread-tools endpoint alone (`Endpoint::new` reads it), never for the servers of an `mcp.json`; `adam-agent` sets it to the process's own leaf (`adam_service::LeafRequestSigner`) when it holds one |
| `FileUploads` (trait: `threshold()`, `available(&context)`, `send(&context, &request, bytes)`), `DynFileUploads`, `send_by_reference(&uploads, ctx, name, media_type, filename, bytes) -> Result<Artifact, String>`, `McpPolicy::file_uploads(uploads)` / `file_uploads_value()` | `uploads/v1`, the seam: where a file over the inline threshold goes. `adam-ui` implements it (`Ui::uploads(threshold)`), a test with a double (`tests/file_uploads.rs`). `send_by_reference` is the one function that turns bytes into the artifact that names them (`Artifact::upload_ref`): a progress line, the upload (given up when the run is cancelled), and for any refusal a sentence the model reads, **never** a fallback to inline. With `McpPolicy::file_uploads`, a file of a `files: true` result over `min(threshold, 4 MiB)` goes by reference when the run can upload; when it cannot, it is refused if the threshold is under 4 MiB (never inlined past the threshold), and left to the usual 4 MiB rule otherwise. **Without it (the default), nothing changes.** No bytes of a file sent by reference are in the result's text, a line, the artifact or a log. A new trait: `FileUploads` has three required methods, so an implementer written against this crate (none exists outside this repository) must provide them |

`Connect`, `Spawn` and `ListTools` are `ErrorClass::Transient` (the server may be up later); every other variant is
`Invalid` (the same files and policy never succeed).

**Breaking change: `Error::BearerBinding { server, why }` is a new variant of the closed enum `Error`** (it is not
`#[non_exhaustive]`, on purpose: a new refusal must fail to compile where it is not handled). A `match` on `Error` with no
wildcard arm stops compiling and needs one more arm (class `Invalid`, like every refusal of the files and the policy);
`Classify` and `Display` need no change. The rest of the change is additive: `CallBearer`, `McpPolicy::bearer_per_call`,
and a hand-written `Debug` for `McpPolicy` (the derived one printed the same settings; the new one adds the bindings).
`adam-assembly` is unchanged: the policy passes through `connect_mcp`, and its `Error::Mcp` already carries any
`adam_mcp::Error` as a source.

## Pictures for the model

With `MODEL_INPUT_MODALITIES=text,image` **and** `mcp` in `MODEL_IMAGE_SOURCES` (off by default: a server's call can carry credentials that were expanded into it, and an image is not scrubbed) an `Image` block of a result is offered to the model: `keep_image` admits it under the run's limits (`MODEL_IMAGE_*`), it rides on the result (`ToolOutput::images`) and the text says `[image shown to you after this result: ...]` or the stand-in line. It is read from the result before the text is made, so nothing changes for a model that cannot see: `[image not included: image/png]` as ever. With `files: true` the image is also shared as a file, as above, and both lines name the same SHA-256; the run keeps the bytes once by that hash. Over 4 MiB (read from the length of the base64, before anything is decoded) or not base64 is a line, never an error; the media type the server declared is cut to the characters of a media type (at most 64) before a line quotes it.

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

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md):

- [A bearer per call](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#a-bearer-per-call)
- [An endpoint a message announces](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#an-endpoint-a-message-announces)
- [Uploads (`uploads/v1`, the agent's side)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#uploads-uploadsv1-the-agents-side)
- [What `mcp.json` means here](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#what-mcpjson-means-here)
- [Files (`files: true`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#files-files-true)
- [Server instructions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#server-instructions)
- [Prompts as commands](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#prompts-as-commands)
- [A call](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#a-call)
- [Security](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#security)
- [Facts about the SDK (instructions and prompts)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#facts-about-the-sdk-instructions-and-prompts)
- [Facts about the SDK](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#facts-about-the-sdk)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#tests)
