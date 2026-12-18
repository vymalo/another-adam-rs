# The `urgency:` key (ADR 0098, slice D10)

`AgentFrontmatter::urgency` is the word of `urgency:` as written (`interactive`, `deferred` or `bulk`, any letter case): how long
the agent's model calls may wait when nobody waits for the run (a firing of a schedule). The loader refuses another word with an
error on the key's line, and warns that a remote subagent ignores it; the assembly turns it into a setting that **never defers a
person's turn**. `adam-model` is a dev-dependency only: a test keeps the loader's words equal to `Urgency::ALL`. The struct gains a
public field, so a literal of it needs `urgency: None` or `..Default::default()`.

## Embedding at build time

Feature `build` (off by default; a crate lists it under `[build-dependencies]`) adds the code
generator. A whole build script:

```rust
// build.rs
fn main() -> Result<(), adam_agent_fs::BuildError> {
    adam_agent_fs::build("agent").emit()?; // "agents" for agents/<name>/
    Ok(())
}
```
