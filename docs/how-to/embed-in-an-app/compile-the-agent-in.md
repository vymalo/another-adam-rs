# Embed: compile the agent in

Part of [the example](the-example.md). `CARGO_MANIFEST_DIR` is the build machine's path, so an application compiles the folder in:

```rust
// build.rs: adam_agent_fs::build("agent").emit()?;
adam::include_agent!(); // AGENT, the folder's agent
let engine = Engine::builder(store, AgentDef::from_manifest(AGENT)?, model, alias).start().await?;
```

