# adam-lsp

The language-server client of the adam-rs coder
([ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-the-coder-is-a-github-pull-request-agent.md), slice 17):
start a language server per run, slot, language and project root, keep it between calls, speak the protocol to it and map
what a model says (a line and a symbol) to what a server wants (a line and a column).

It moved out of [`adam-coder`](../adam-coder/README.md) so the client builds and tests on its own. **The three tools the
model sees stay in the coder**: `file_diagnostics`, `find_definition` and `find_references` are declared in
`adam_coder::tools::lsp`, with their names, schemas and descriptions, and call this crate. The coder re-exports the modules
(`adam_coder::tools::lsp::{position, rpc, server, table}`), so a path that named them still works.

## Where it sits

Above [`adam-code-tools`](../adam-code-tools/README.md) and [`adam-workspace`](../adam-workspace/README.md), below the coder.
It takes from `adam-code-tools` the shell a server runs in (`shell::shell_spec`), the process pool's seats
(`shell::seat_of`, `spawn_seated`), the process-group kills (`shell::kill_group`, `kill_group_blocking`, `kill_leftovers`), the
confined read of a file (`confine::open_for_read`) and the `Redactor`. It does not depend on `adam-coder`: what a caller must
compare after a call (the state of a slot, for a *safe* server) is a value of the caller's own type that the server keeps as
`dyn Any` (`Gate::remember_reference`, `Gate::reference`).

## API

| Item | What |
|---|---|
| `table::{Language, Mode, ServerSpec, ServerTable, Settings}` | the closed table of servers (Rust, TypeScript and JavaScript, Python, Go, Dart, C and C++, TOML, YAML, JSON, shell, Dockerfile): code, never a setting; `Mode` is `Safe` or `Full` |
| `rpc::{Client, Peer, RpcError, MAX_MESSAGE_BYTES, MAX_PRELUDE_BYTES}` | JSON-RPC 2.0 over `Content-Length` frames, with a bound on everything a server sends |
| `position::{Encoding, Found, file_uri, path_of_uri, find_symbol, split_lines, to_chars, to_server}` | line and symbol to column in the encoding the server agreed to; paths and `file://` URIs |
| `server::{Servers, Server, Gate, Want, Key, Probe, ServerInfo, StartError, ...}` | the registry (`get_or_start`, `stop_run` and the other stop points), one server per `Key`, its sync, readiness and diagnostics |
| `ask::{wait_of, position_of, project_root, locations_of, Loc, BEYOND_ENVIRONMENT, ...}` | the limits of a call, the checks of the model's arguments, the project root of a file, the places a server names |

The crate root re-exports `Servers`, `Probe`, `ServerInfo`, `Language`, `Mode`, `ServerSpec`, `ServerTable` and `Settings`.

## Features and variables

None: the crate has no feature and reads no environment variable. The coder's `CoderSettings` carry the idle time, the
bound on servers and the kill wait; a caller passes them in a `server::Want`.

## Safety

A server is never trusted: what it sends is bounded, `workspace/applyEdit` is answered `applied: false`, and every
process of a server is killed by group and by the environment's own `kill` at each stop point. A *safe* server must leave the
slot as it found it; the comparison is the caller's, and a difference stops the server. The crate forbids `unsafe` (the
kills go through the shell's `kill`) and takes no `std::sync` lock (ADR 0101).

## Tests

Unit tests sit beside the code: `ask` (limits, argument checks, project root, locations), `position`, `rpc` (framing and
bounds), `server` (the registry, with the stand-in servers of its own test module) and `table`. The tests that drive a whole
server through the coder's tools, with the scripted server `adam-lsp-script`, stay in
`crates/adam-coder/tests/language_servers.rs`: they need the coder's fixture, and a binary is only reachable from the tests
of the package that builds it.

```sh
cargo nextest run -p adam-lsp --locked
```
