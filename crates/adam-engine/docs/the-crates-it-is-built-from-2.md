# The crates it is built from (2)

| Crate | Built without |
|---|---|
| [`adam-a2a-runtime`](../../adam-a2a-runtime/README.md), [`adam-a2a`](../../adam-a2a/README.md) | `push`, and `server`: the backend port and the A2A types are data here |
| [`adam-ui`](../../adam-ui/README.md) | `thread-tools`: `Ui::embedded` and `Ui::screen` |
| [`adam-assembly`](../../adam-assembly/README.md) | `remote` (unless the engine's own feature `remote` is on; and `mcp`, unless its feature `mcp` is on): no remote (`a2a:`) subagents, so no A2A client, HTTP client or TLS; `bind` refuses one with `Error::RemoteNotEnabled` ([Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)) |
