# Embedding at build time

Feature `build` (off by default; list it under `[build-dependencies]`) adds the generator.

```rust
// build.rs
fn main() -> Result<(), adam_agent_fs::BuildError> {
    adam_agent_fs::build("agent").emit()?; // "agents" for agents/<name>/
    Ok(())
}
// src/main.rs (the crate depends on `adam`, which re-exports this crate)
adam::include_agent!();          // AGENTS, AGENT and PACKAGE
let root = AGENT.to_manifest()?; // the owned AgentManifest
```

![cargo runs build.rs, which loads the directory with Dir, prints directives, and writes the generated source that rustc includes.](build.svg)

`emit()` loads the directory with `Dir` (the parser of the run-time path) and prints cargo directives:

| Directive | When |
|---|---|
| `cargo::rerun-if-changed=PATH` | the directory and every file in it. Nothing if the directory is missing (a missing path reruns every build) |
| `cargo::error=path:line: message` | every error; with `.strict()` every warning. `path` is relative to the package. The build fails and `emit()` returns `Err` |
| `cargo::warning=path:line: message` | every warning |

`cargo::error` needs cargo 1.84 or newer. `OUT_DIR/adam_agent.rs` and `adam_manifest.json` are written only
when their bytes changed, so an unchanged agent does not rebuild the crate.

Options and the generated file: [generated file](generated-file.md).
