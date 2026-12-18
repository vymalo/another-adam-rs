# The local stack: the coder and the agent

| Service | Host address | What it is |
|---|---|---|
| `coder` (profile `app`) | `http://127.0.0.1:8080/` | the coder built from `docker/coder/Dockerfile`, bearer `dev-token`; `crates/adam-coder/agent` mounted read-only at `/etc/adam/agent` |
| `github-mcp` (profile `app`) | none (the coder's network) | the real GitHub MCP server (`github-mcp-server http --read-only`), the coder's sidecar with no credential; idle here, the coder reads `mock-github-mcp` |
| `agent` (profile `app`) | `http://127.0.0.1:8084/` | `adam-agent` from the **coder's image** (entrypoint `tini -- adam-agent`), token `dev-token`, serving `dev/agents/assistant/agent`, model `mock-assistant`; shares the coder's database (runs scoped by agent name). Its model is profiled by [`model-aliases.json`](../../../dev/agents/assistant/model-aliases.json) with reasoning levels `none`, `low`, `medium`, `high` over `reasoning_effort`; its card lists `reasoning/v1` |

- The coder waits for `postgres`, `mock-openai`, `mock-github`, `git-server`.
- Its `mcp.json` here is `dev/coder-agent/mcp.json`, mounted over the folder's, with `GITHUB_MCP_URL=http://mock-github-mcp:8080`
  and `MCP_ALLOW_INSECURE=true` (dev only). `CREATE_REPO_OWNERS` is `scratch`.
- A dummy token is used unless `-f dev/compose.github-app.yaml` is added ([overrides](overrides.md)).
- Ports use variables ([Environment](../environment/07-the-egress-proxy-git-sandbox-and-local-stack-03.md#local-stack-composeyaml)).
  `ADAM_BUILD_REVISION` in `.env` sets the cards' revision (`0.1.0+<sha7>`); unset: `unknown`.
