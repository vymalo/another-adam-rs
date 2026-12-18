# Urgency (ADR 0098, slice D10)

A path may name the directory that holds `agent/` (or `agents/`), or that directory itself. `agents/` is
accepted when it holds exactly one agent: a process serves one. `digest` is the digest of the manifest and
the bytes of the files its skills bundle, so the same files read from a folder and embedded by `build.rs`
have the same digest (a test compares them on the fixture); a startup log line with it says which files a
process runs. `AgentDef::from_dir(path)` is the one-shot `from_source(&Dir::new(root), Strictness::Lenient)`
for a path that may hold several agents, with `ADAM_AGENT_DIR` replacing the path.

## Urgency (ADR 0098, slice D10)
