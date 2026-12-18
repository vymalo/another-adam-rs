# adam-lsp: API

| Module | What |
|---|---|
| `table` | `Language`, `Mode` (`Safe` or `Full`), `ServerSpec`, `ServerTable`, `Settings`: the closed table of servers (Rust, TypeScript and JavaScript, Python, Go, Dart, C and C++, TOML, YAML, JSON, shell, Dockerfile). It is code, never a setting |
| `rpc` | `Client`, `Peer`, `RpcError`, `MAX_MESSAGE_BYTES`, `MAX_PRELUDE_BYTES`: JSON-RPC 2.0 over `Content-Length` frames, bounded |
| `position` | `Encoding`, `Found`, `file_uri`, `path_of_uri`, `find_symbol`, `split_lines`, `to_chars`, `to_server`: a line and symbol to a column in the agreed encoding |
| `server` | `Servers` (`get_or_start`, `stop_run` and the other stop points), `Server`, `Gate`, `Want`, `Key`, `Probe`, `ServerInfo`, `StartError`: one server per `Key`, with its sync, readiness and diagnostics |
| `ask` | `wait_of`, `position_of`, `project_root`, `locations_of`, `Loc`, `BEYOND_ENVIRONMENT`: call limits, argument checks, a file's project root, the places a server names |

The crate root re-exports `Servers`, `Probe`, `ServerInfo`, `Language`, `Mode`, `ServerSpec`, `ServerTable` and `Settings`.
