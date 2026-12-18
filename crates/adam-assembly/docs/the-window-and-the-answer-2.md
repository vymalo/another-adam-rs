# The window and the answer (2)

`Error` is a closed enum (`InvalidUrgency`, `UnknownRetryTool` and `InvalidRetry` are the newest variants; `RemoteNotEnabled` is one in every build: see
[Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)); every variant about the files carries an `Origin { agent, file }`, printed as
``agent `coder/reviewer` (agent/subagents/reviewer.md)``. All are `ErrorClass::Invalid` (the same input
never succeeds) except `Manifest`, which keeps its source's class (a folder that is not there is `NotFound`), and `Mcp`, which keeps the class of the MCP
client's error in its `class` field (a server that is down is transient). `Mcp` is a variant of every build, with
or without the feature `mcp`, and its `source` is an opaque `Box<dyn Error + Send + Sync>` (with the feature, an
`adam_mcp::Error`: `source.downcast_ref::<adam_mcp::Error>()`), so that the feature adds nothing to the enum. `bind` and `model` return the first
problem found, in the order of the tables above.
