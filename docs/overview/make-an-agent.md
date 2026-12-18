# Make your own agent

An agent is a folder with an `instructions.md`: a YAML header (name, limits, the card other agents read) and the instructions in Markdown. Copy the Assistant, change the words, restart:

```sh
cp -R dev/agents/assistant/agent /tmp/my-agent && chmod -R a+rX /tmp/my-agent
AGENT_FOLDER=/tmp/my-agent docker compose --profile app up -d --wait agent
```

For tools, add `skills/`, `subagents/`, `commands/` or an `mcp.json`: [the agent files](../reference/agent-files.md).

More: [write an agent](../how-to/write-an-agent.md) and [embed adam](../how-to/embed-adam.md) in your own Rust program.
