# Run-time folders (no feature) (2)

```rust
use adam::{AgentFolder, agent_dir_from_env};

// ADAM_AGENT_DIR=/etc/adam/agent; unset or blank: the copy embedded at build time.
let def = match agent_dir_from_env() {
    Some(path) => {
        let folder = AgentFolder::load(path)?;             // exit 78 on `Err`: the files are wrong
        for warning in &folder.warnings { tracing::warn!("{warning}"); }
        tracing::info!(root = %folder.root.display(), digest = %folder.digest, "agent files");
        folder.def
    }
    None => AgentDef::from_manifest(AGENT)?,
};
let assembly = def.var("max_check_cycles", 3).bind(tools)?.model(model, "alias")?;
```
