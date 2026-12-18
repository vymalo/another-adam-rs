# MCP servers from the folder

`agent/mcp.json`, and one next to each subagent's file, names the servers whose tools the agent gets, as `<server>__<tool>`. Each worker connects them once at startup. The format is [`adam-mcp`](../../../crates/adam-mcp/README.md)'s; see also [MCP tools at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#mcp-tools-at-run-time-feature-mcp).

A researcher is a persona, a `web-research` skill and this file:

```json
{
  "mcpServers": {
    "search": {
      "type": "http",
      "url": "https://search.example.com/mcp",
      "headers": { "Authorization": "Bearer ${SEARCH_TOKEN}" },
      "tools": ["web_search"]
    }
  }
}
```

The agent gets `search__web_search`. `tools` keeps only what it lists; without it, every tool of the server is taken. `tools: ['search__*']` in the instructions selects them.

An agent with `tools_loading` `lazy` (default) or `searchable` reaches them through one loader, `load__group__mine`. Exceptions: the contract's own tools, and servers the orchestrator lists with `loading: eager`. An `eager` agent has them all in every request (ADR 0066, S2).

The client also works against a stateless server (`POST /mcp` answered with JSON, no `Mcp-Session-Id`, `405` for `GET` and `DELETE`), verified 2026-10-01.

More: [instructions, timeouts and prompts](mcp-startup.md). Back to [adam-agent](../README.md).
