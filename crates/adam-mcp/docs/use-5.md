# Use (5)

| `Error` | closed enum, every variant names the server and none carries a value from a variable: `Var`, `StdioNotAllowed`, `SseUnsupported`, `Url`, `UrlSecret` (names the variable), `Header`, `Name`, `Spawn`, `Connect`, `ListTools`, `UnknownTool`, `BearerBinding` (a bearer-per-call binding the file or the bearer does not fit) |
| `VarProblem`, `UrlProblem` | closed enums inside `Error::Var` and `Error::Url` |
| `ExtraRoots` (`from_pem`, `read(path)`, `len`), `RootsError`, `MAX_CA_FILE_BYTES` | the PEM bundle of `MCP_CA_FILE`, checked with the TLS backend when it is read (a file that cannot be read, is not PEM, holds no certificate or is over 1 MiB is an error at startup); `Debug` says how many. `tests/ca_file.rs` reaches a TLS server of a test CA with and without it (the fixtures are `adam-model-openai`'s) |
| `DEFAULT_RESULT_BYTES`, `MIN_RESULT_BYTES` | 16 KiB and 256 bytes: the default and the floor of `McpPolicy::result_bytes` (ADR 0090) |
| `MAX_RESULT_BYTES` | **deprecated**: the old name of the bound, now `DEFAULT_RESULT_BYTES` (16 KiB; it was 64 KiB). **Behaviour change (ADR 0090):** a result between 16 KiB and 64 KiB, whole before, is now kept and paged; a deployment that wants the old bound sets `McpPolicy::result_bytes(64 * 1024)` |
