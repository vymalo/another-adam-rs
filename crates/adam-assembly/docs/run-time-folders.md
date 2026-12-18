# Run-time folders (no feature)

An agent need not be embedded. `AgentFolder::load(path)` reads one agent's folder at startup with the
loader `build.rs` uses (lenient: warnings returned, errors `Err`). A deployment changes instructions, card,
skills or `mcp.json` by changing a mounted folder, no build. A change on disk shows at the next start.

![Folder path: the environment variable picks a folder or the embedded copy; load, bind and model can each refuse.](folder.svg)

```rust
let def = match adam::agent_dir_from_env() {            // ADAM_AGENT_DIR; unset or blank: embedded
    Some(path) => {
        let folder = AgentFolder::load(path)?;          // exit 78 on `Err`
        for w in &folder.warnings { tracing::warn!("{w}"); }
        folder.def
    }
    None => AgentDef::from_manifest(AGENT)?,
};
```

A path may be the directory holding `agent/` (or `agents/`), or that directory. `agents/` must hold
exactly one agent (`Error::NotOneAgent`): a process serves one. `digest` covers the manifest and the bytes of
the files its skills bundle, so a folder and the same files embedded by `build.rs` have one digest; log it to
say which files a process runs. `AgentDef::from_dir(path)` is the one-shot form for a path that may hold
several agents.
