# `#[tool]` (9)

```rust
use adam_llm_agent::{ToolError, ToolOutput};
use adam_macros::tool;

/// Echo the text back.
#[tool(crate = ::adam_llm_agent)]
async fn echo(text: String) -> Result<ToolOutput, ToolError> {
    Ok(ToolOutput::text(text))
}
```

`adam_llm_agent::__private` carries the paths the generated code needs (`serde`, `schemars`,
`async_trait`, `spec_for`, `parse_args`, ...), so the crate using the macro needs none of them itself.
Your own `#[derive(Deserialize, JsonSchema)]` types (for `#[args]`, or as an argument type) still need
`serde` and `schemars` in your `Cargo.toml`; `adam-llm-agent`'s `schema` feature enables schemars'
`derive`.

### Agent directories: `include_agent!`

An agent written as Markdown files (`agent/instructions.md`, skills, subagents, `mcp.json`) is
compiled into the binary by a build script and included with one line.

```toml
[dependencies]
adam = "0.1"

[build-dependencies]
adam-agent-fs = { version = "0.1", features = ["build"] }
```

```rust,ignore
// build.rs: parses and validates agent/ before rustc runs; a mistake is a build error with
// file:line, and a new or changed file reruns the script.
fn main() -> Result<(), adam_agent_fs::BuildError> {
    adam_agent_fs::build("agent").emit()?;
    Ok(())
}
```
