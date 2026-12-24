# Profiles

`ADAM_PROFILE` picks one when the process starts (ADR 0109). It is read from the environment, before the configuration file, because it decides which table of settings the file is read against. Any other value is exit 78.

| | `chat` (default) | `coder` |
|---|---|---|
| Agent folder | `ADAM_AGENT_DIR`, required | embedded, or `ADAM_AGENT_DIR` |
| Tools | the folder's `mcp.json`, and `questions`, `show`, `ui_catalog`, `plan_work`, `plan_check`, `plan_add` ([`adam-ui`](../../../crates/adam-ui/README.md)) | nine own tools: worktree, files, commands, checks, git, pull request ([`adam-coder`](../../../crates/adam-coder/README.md)) |
| Tiers | up to `MAX_ACCESS_TIER` (default `auto`) | the tiers of ADR 0106, from `auto` |
| Settings | shared, plus `MAX_ACCESS_TIER`, `APPROVAL_TOOLS`, `A2A_ALLOW_INSECURE_REMOTES` | shared, plus [the coder's](../../../docs/reference/environment/06-the-coder.md) |

A setting that belongs only to the other profile is exit 78 (`GITHUB_TOKEN` under `chat`). The message names the variable, never its value.

Both profiles register one plugin, `audit`: one log line per event, plus an OTLP record when an endpoint is set. Any other plugin name is exit 78 ([plugins](../../../crates/adam-coder/docs/audit-and-images.md)). Both list `uploads/v1` on the card ([setting](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md)).

`adam-egress` and the git sandbox are separate processes, sidecars of the coder. There is no `adam-coder` binary: it is `adam-agent` with `ADAM_PROFILE=coder`.

Back to [adam-agent](../README.md).
