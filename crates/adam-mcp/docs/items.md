# adam-mcp: items

- `McpServers`: `connect(&McpConfig, &Env, &McpPolicy)`, `tools()`, `names()`, `shutdown()`. 
- `instructions()`: what the servers said about themselves, scrubbed, at most 2 KiB a server and 8 KiB in all. `instructions_by_server()` keeps them apart.
- `prompt_commands()`: each prompt as a `PromptCommand` (`name()`, `description()`, `argument_hint()`, `server()`, `expand(&[String])`, `expand_text(&str)`). Errors: `PromptError`.
- `Env`: values for `${VAR}`, tried before the source, held as secrets. `Env::source(..)` replaces the process environment as the source. `adam_core::NoSecrets` refuses every name (ADR 0047).
- `CallBearer`: the deployment's trait, `for_listing()` and `for_call(tool, &arguments)`, each a `SecretString` or `ToolError`.
- `ExtraRoots` (`from_pem`, `read(path)`): the `MCP_CA_FILE` bundle. A file that is unreadable, not PEM, empty of certificates or over 1 MiB is a startup error.
- `Error` is closed. Each variant names the server and never a variable's value: `Var`, `StdioNotAllowed`, `SseUnsupported`, `Url`, `UrlSecret`, `Header`, `Name`, `Spawn`, `Connect`, `ListTools`, `UnknownTool`, `BearerBinding`. `Connect`, `Spawn` and `ListTools` are `Transient`; the rest are `Invalid`.

**Breaking:** `Error::BearerBinding` is new. The enum is closed on purpose, so a `match` with no wildcard needs one more arm (`Invalid`).

**Behaviour change (ADR 0090):** `MAX_RESULT_BYTES` is deprecated for `DEFAULT_RESULT_BYTES` (16 KiB, was 64 KiB). A result in between is now paged. For the old bound, set `result_bytes(64 * 1024)`.
