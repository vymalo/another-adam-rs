# Roadmap: incomplete, runtime features

Part of the [roadmap](../../ROADMAP.md).

| What | State | What would prove it |
|---|---|---|
| A subagent in the background, as a session (ADR 0045) | 7 of 8; the coder's kept-open helpers partly built | the coder keeps a helper open across rounds |
| Hooks (ADR 0050) | hooks, `plugins:`, `audit`, the program adapter, the hooks file and switch, and `config.hooks.*` are built. The coder registers `audit`; the dev program vetoes every push (2026-12-13) | `dev/hooks-e2e.sh` green on main |
| A repository's own environment (ADR 0052) | image, pulled digest, lifecycle commands (once per pod, 10 minutes, a failure refuses), `containerEnv`, `remoteEnv` and the reset on `devcontainer.json` change are built | its acceptance |
| The memory (ADR 0081; ANR-1461) | ports, in-folder, in-process, PostgreSQL, MongoDB and Redis adapters and two tools are built; the coder serves a prepared repository's approved lessons after `AGENTS.md` ([instructions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/coder-agent.md#project-instructions)). The promotion pass (ADR 0096) is off by default; L1 is on in both binaries | the paired study in the bench |
| The engine (`adam-engine`; #783) | a chat agent on SQLite; phones type-checked only; MCP, remote subagents and an access tier behind features. Not on Windows yet (`adam-git-sandbox`, `adam-workspace` ported, #950 to #952). ADR 0114 (proposed) designs the backend | an application on a phone; `adam-engine` in the Windows check |
