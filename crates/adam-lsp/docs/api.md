# API

| Item | What |
|---|---|
| `table::{Language, Mode, ServerSpec, ServerTable, Settings}` | the closed table of servers (Rust, TypeScript and JavaScript, Python, Go, Dart, C and C++, TOML, YAML, JSON, shell, Dockerfile): code, never a setting; `Mode` is `Safe` or `Full` |
| `rpc::{Client, Peer, RpcError, MAX_MESSAGE_BYTES, MAX_PRELUDE_BYTES}` | JSON-RPC 2.0 over `Content-Length` frames, with a bound on everything a server sends |
| `position::{Encoding, Found, file_uri, path_of_uri, find_symbol, split_lines, to_chars, to_server}` | line and symbol to column in the encoding the server agreed to; paths and `file://` URIs |
| `server::{Servers, Server, Gate, Want, Key, Probe, ServerInfo, StartError, ...}` | the registry (`get_or_start`, `stop_run` and the other stop points), one server per `Key`, its sync, readiness and diagnostics |
| `ask::{wait_of, position_of, project_root, locations_of, Loc, BEYOND_ENVIRONMENT, ...}` | the limits of a call, the checks of the model's arguments, the project root of a file, the places a server names |

The crate root re-exports `Servers`, `Probe`, `ServerInfo`, `Language`, `Mode`, `ServerSpec`, `ServerTable` and `Settings`.
