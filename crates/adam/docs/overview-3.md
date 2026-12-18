# Overview (3)

| `mcp` | no | `mcp.json` tools: `adam::mcp` (the MCP client: `McpPolicy`, `Env`, `McpServers`) and `AgentDef::connect_mcp`, which connects each agent's MCP servers at startup and gives it their tools as `<server>__<tool>` (turns on `adam-assembly/mcp`; see [MCP tools](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#mcp-tools-feature-mcp)). Off by default: a build cannot start a process or reach a server because an `mcp.json` said so unless it opts in |
| `dev` | no | dev reload: `adam::LiveAssembly` watches the agent directory and swaps the agents when a file changes (turns on `adam-assembly/dev`, which brings `notify`). Off by default, so a release build cannot watch and reload prompts unless it opts in. Reading a folder once, at startup, needs no feature: `adam::AgentFolder` |

**Breaking:** remote subagents are the feature `remote`. A crate that depends on `adam` with `default-features = false`
(for example `features = ["macros"]`) had them and now has not: it still compiles, and `bind` refuses an `a2a:` subagent
with `Error::RemoteNotEnabled`. Add `"remote"` to its features to keep them.
