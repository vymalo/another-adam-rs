# Roadmap: incomplete, runtime features

Part of the [roadmap](../../ROADMAP.md).

| What | State | What would prove it |
|---|---|---|
| A repository's own environment (ADR 0052) | image, pulled digest, lifecycle commands (once per pod, 10 minutes, a failure refuses), `containerEnv`, `remoteEnv` and the reset on `devcontainer.json` change are built | its acceptance |
| The memory (ADR 0081; ANR-1461) | ports, in-folder, in-process, PostgreSQL, MongoDB and Redis adapters and two tools are built; the coder serves a prepared repository's approved lessons after `AGENTS.md`. The promotion pass (ADR 0096) is off by default; L1 is on in both binaries | the paired study in the bench |
| The engine (`adam-engine`; #783) | a chat agent on SQLite; phones type-checked only; MCP, remote subagents and an access tier behind features. On Windows it builds and its file tools work (slice 8). They refuse every symbolic link, by decision ([why](../reference/workspace-and-environments.md#links-on-windows)). A command runs in a Job Object that a timeout or a cancel ends (slice 9); `adam-store-sqlite` builds on Windows (slice 10; `LockFileEx`); the unit tests of `adam-code-tools` run on Windows (slice 11); `adam-confine` holds a command to its limits with a Job Object (slice 10); the engine's resume tests run on Windows (slice 12; the `windows-test` job passed them on 2026-12-20). ADR 0114 (proposed) designs the backend | an application on a phone |
