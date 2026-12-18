# The two profiles

One binary, `adam-agent`, runs either profile, chosen by `ADAM_PROFILE` (ADR 0109). The coder image `ghcr.io/vymalo/another-adam-rs/coder` carries it with the toolchains the `coder` profile needs.

| | `coder` (`adam-coder`) | `chat` (`adam-agent`, default) |
|---|---|---|
| Does | Adam: answers, researches, writes documents, takes a coding task to a verified pull request | serves **any agent folder** |
| Tools | 17 own tools (workspace, files, checks, git, pull request), the screen's `questions`, `show`, `ui_catalog`, the plan's `plan_work`, `plan_check`, `plan_add` | the folder's MCP and skill tools, the screen's and plan's tools, one per subagent |
| Needs | model, GitHub, a workspace | a model; no workspace, no GitHub |
| State | Postgres, plus files under `WORKSPACE_ROOT` | Postgres |
| Prompt, card | `crates/adam-coder/agent` (embedded, or `ADAM_AGENT_DIR`) | `ADAM_AGENT_DIR`, required |

`adam-agent` has no embedded agent (ADR 0005). How the coder works: [the coder agent](../../reference/coder-agent.md). Deploying it: [guide](../../how-to/deploy-the-coder.md).
