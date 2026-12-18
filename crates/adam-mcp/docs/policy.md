# adam-mcp: `McpPolicy`

What the deployment decides. `Debug` never shows a token.

| Setting | Default | Meaning |
|---|---|---|
| `allow_stdio` | off | local processes are refused unless on |
| `allow_insecure` | off | plain `http` |
| `allow_url_secrets` | off | no `${VAR}` in a `url`; if on, filter the `rmcp` log target |
| `inherit_env` | off | a child inherits the environment |
| `connect_timeout` | 30 s | |
| `call_timeout` | 60 s | a server's own `timeoutSecs` and `connectTimeoutSecs` replace both |
| `max_call` | 900 s | the most any server is waited for, for a call and a connection each, **whoever asked**. Lowering it warns. Never under 1 s. Binaries: `MCP_MAX_CALL_SECS` |
| `thread_tools_max_call` | 3600 s | cap on a call to the thread-tools endpoint |
| `result_bytes` | 16 KiB | the most of a result the model reads **whole**; floor 256. A longer text is paged. It equals the coder's `CHECK_OUTPUT_TAIL_BYTES`, so MCP results and command output share one bound (ADR 0090) |
| `trust_roots(ExtraRoots)` | none | certificates for every `https` server **beside** the defaults (`MCP_CA_FILE`). A private CA means `https` in the cluster, with `allow_insecure` still off |
| `bearer_per_call(server, origin, bearer)` | none | a bearer per call for one server and origin |
| `thread_tools_signer` | none | signs the thread-tools endpoint only ([endpoint](endpoint.md)) |
| `file_uploads` | none | `uploads/v1`; without it nothing changes |

An MCP tool's time limit is `call_timeout` + `connect_timeout` + 10 s (100 s), so a call that dials again fits (`Tool::time_limit`).
