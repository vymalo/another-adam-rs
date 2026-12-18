# Where it sits (2)

It depends on `adam-agent-fs`, `adam-llm-agent`, `adam-model`, `adam-runtime`, `adam-error`,
`adam-core`, `async-trait`, `jiff`, `serde`, `serde_json`, `thiserror`, `tokio` (a lock and a timeout), `secrecy` (the tokens)
and `tracing`, on the A2A client for remote subagents (`a2a-client-lf`, `a2a-lf`, `reqwest`, `url`) behind the feature
`remote`, **on by default** (see [Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)), on `adam-a2a` and
`adam-a2a-runtime` (its `ChildSessions` type, both without their defaults) behind the feature `sessions` (the
sessions of local subagents alone: no A2A server or client, what `adam-engine` turns on), and with their defaults behind
the feature `a2a` (which turns `remote` and `sessions` on), on [`adam-mcp`](../../adam-mcp/README.md) behind the feature `mcp` (the MCP client; see
[MCP tools](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#mcp-tools-feature-mcp)), and, behind the feature `dev` only, on [`notify`](https://crates.io/crates/notify) (see
