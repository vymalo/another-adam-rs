# Build time: `build.rs` and `include_agent!`

`adam_agent_fs::build("agent").emit()` in `build.rs` and `adam::include_agent!()` in the crate ship an agent: the
directory is parsed, validated and embedded at build time. So a mistake stops the build before rustc runs and nothing is
parsed at startup. The `Dir` source reads the same files at run time; tests assert the embedded `Package` equals it.

![The build: load, validate, generate, compile](build-time.svg)

- **Diagnostics are build errors:** `cargo::error=path:line: message` (or `cargo::warning=`). A warning fails the build
  under `.strict()`. Nothing is written for a refused directory; the watch list is printed anyway so a fix rebuilds.
- **Rerun tracking:** `cargo::rerun-if-changed` for the directory and every file. `OUT_DIR/adam_agent.rs` is rewritten
  only when its bytes change (*verified 2026-09-29*, cargo 1.94.1).
- **The generated file** defines `AGENTS`, `AGENT` (the one agent of an `agent/` package) and `PACKAGE`, as `'static`
  data. `mcp.json` is `include_str!` and stays unexpanded, so no secret passes the build. Skill resources are
  `include_bytes!` (at most 1 MiB per skill). Each agent has a SHA-256 `digest`, equal for a directory (`Dir::digest`) and
  its embedded copy (`EmbeddedAgent::verify`).
- **Versions must match:** the crate that runs `build()` and the binary use the same `adam-agent-fs`.

Details: [`adam-agent-fs` README](../../../crates/adam-agent-fs/README.md#embedding-at-build-time).
