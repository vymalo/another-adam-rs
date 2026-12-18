# The `urgency:` key (ADR 0098, slice D10) (2)

```rust
// src/main.rs (or lib.rs); the crate depends on `adam`, which re-exports this crate as `adam::agent_fs`
adam::include_agent!();          // AGENTS, AGENT (an `agent/` package) and PACKAGE

let root = AGENT.to_manifest()?; // the owned AgentManifest, when you want to walk it
println!("{} {}", AGENT.name, AGENT.digest);
```

`emit()` reads `CARGO_MANIFEST_DIR`, `CARGO_PKG_NAME` and `OUT_DIR`, loads the directory with
[`Dir`](../src/source.rs) (the parser and the validator of the run-time path), and prints cargo
directives:

| Directive | When |
|---|---|
| `cargo::rerun-if-changed=PATH` | the agent directory and every file and directory in it (so a new file rebuilds, and so does an ignored file that is renamed into place). Nothing when the directory does not exist: a missing path would make the script rerun on every build |
| `cargo::error=path:line: message` | every error; with `.strict()` every warning too. `path` is relative to the package root, so editors and CI link it. The build fails, and `emit()` returns `Err` |
| `cargo::warning=path:line: message` | every warning |
