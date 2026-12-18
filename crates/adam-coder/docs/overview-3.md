# Overview (3)

It is durable (every model and tool step is journaled by `adam-runtime`, so a
restarted worker replays instead of repeating a side effect) and addressable
(an A2A 1.0 server from `adam-a2a`, backed by `adam-a2a-runtime`). By default one
process serves A2A and runs the workers; replicas share one Postgres. `ROLE` splits
the two halves into separate processes (see [Roles](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#roles)); a control plane
needs no model or GitHub configuration.

**The language-server client is its own crate.** `file_diagnostics`, `find_definition` and `find_references` are declared
here (`tools::lsp`), with the names, schemas and descriptions the model reads; the client they call (the table of servers, the
JSON-RPC, the position mapping and the server registry) is [`adam-lsp`](../../../crates/adam-lsp/README.md), and
`tools::lsp::{position, rpc, server, table}` re-export it. `adam-lsp-script`, the scripted server of the tests, stays here.
