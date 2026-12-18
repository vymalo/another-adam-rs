# The exit code

`adam_coder::exit_code` (`crates/adam-coder/src/exit.rs`) is `adam_service::exit_code_with` (`crates/adam-service/src/exit.rs`)
plus the coder's own errors (a workspace, the agent files). It walks the `anyhow` chain from the outside in and takes the
first match:

| Error | Exit |
|---|---|
| `ConfigError` | 78 |
| a typed error (`StoreError`, `OpenAiConfigError`, `WorkspaceError`, `RuntimeError`, `StoppedUnexpectedly`) | by its class, see [classes](classes.md) |
| a panicked task | 70 |
| a plain `std::io::Error` (a port that cannot bind, a directory that cannot be created) | 71 |
| anything else | 1 |

The process logs one structured line, `adam-agent failed`, with the whole cause chain and none of the process's secrets.
The values are BSD `sysexits.h` numbers (*unverified*).
