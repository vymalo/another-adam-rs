# adam

The facade of adam-rs: one dependency to write an agent. It re-exports
[`adam-llm-agent`](../adam-llm-agent/README.md), `#[tool]`, and the model, runtime, core and error
crates (`adam::model`, `adam::runtime`, ..),
[`adam-agent-fs`](../adam-agent-fs/README.md) as `adam::agent_fs` and
[`adam-assembly`](../adam-assembly/README.md) as `adam::assembly`. It adds a `prelude` and `include_agent!`.
Agent files: [`agent-files.md`](../../docs/reference/agent-files.md).

| Feature | Default | What |
|---|---|---|
| `macros` | yes | `#[tool]` |
| `remote` | yes | `a2a:` subagents; off, `bind` returns `RemoteNotEnabled` |
| `a2a` | no | `Assembly::card` |
| `mcp` | no | `mcp.json` tools as `<server>__<tool>`; off, no file can start a process |
| `dev` | no | `LiveAssembly` reloads the agent directory on change |

`adam::AgentFolder` reads one folder at startup (`ADAM_AGENT_DIR`), no feature needed.

## A tool

```rust
use adam::prelude::*;

/// Get the current weather for a city.
#[tool]
pub async fn get_weather(
    /// The city, for example "Berlin"
    city: String,
) -> Result<String, ToolError> {
    Ok(format!("{city}: 18 degrees"))
}

assert_eq!(GetWeather.spec().name, "get_weather");
```

Options: [the `#[tool]` macro](docs/tool-macro.md).

## An embedded agent

`adam_agent_fs::build("agent").emit()?` in `build.rs` validates `agent/`.
`adam::include_agent!();` then gives `AGENT`, `AGENTS` and `PACKAGE`, all `'static`.
Example: [`adam-agent-fixture`](../adam-agent-fixture/README.md).

Test: `cargo test -p adam`; `TRYBUILD=overwrite` regenerates snapshots.
