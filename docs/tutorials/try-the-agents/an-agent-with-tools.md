# Try the agents: an agent with tools, and your own

Part of [try the agents](../try-the-agents.md).

The painter's [`mcp.json`](../../../dev/agents/painter/agent/mcp.json) gives it a (mock) image server:

```sh
AGENT_FOLDER=./dev/agents/painter/agent AGENT_MODEL=mock-painter AGENT_MCP_ALLOW_INSECURE=true \
  docker compose --profile app up -d --wait agent
cargo xtask dev chat http://127.0.0.1:8084 "[mock:paint] a red dot"
```

It ends with a picture as a file artifact. Run `docker compose --profile app up -d agent` to put the Assistant back.

Write your own: copy a folder, edit, restart (no rebuild; the folder is read at start).

```sh
cp -R dev/agents/assistant/agent /tmp/my-agent && chmod -R a+rX /tmp/my-agent
$EDITOR /tmp/my-agent/instructions.md      # display_name, card.name, the "In one sentence" line, the rules
AGENT_FOLDER=/tmp/my-agent docker compose --profile app up -d --wait agent
cargo xtask dev chat http://127.0.0.1:8084 hi
```

Skills, subagents, commands and MCP servers are more files in the folder: [write an agent](../../how-to/write-an-agent.md),
[agent files](../../reference/agent-files.md).
