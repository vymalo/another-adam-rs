# Startup

```mermaid
sequenceDiagram
    participant A as caller
    participant X as expand and check (no I/O)
    participant S as MCP server
    A->>X: McpConfig, Env, McpPolicy
    Note over X: for every server, in name order: sse refused, stdio only when allowed,<br/>a ${VAR} in a url refused (unless opted in), ${VAR} expanded (a missing one is an error),<br/>URL and headers checked
    loop each server, in name order
        X->>S: start the process or dial, initialize (one deadline, connect_timeout, for this and both listings)
        S-->>X: initialized
        X->>S: tools/list, every page
        S-->>X: tools
        Note over X: the allow-list keeps the listed tools in its order (a missing one is an error),<br/>without one, names that do not fit are skipped with a warning
    end
    X-->>A: McpServers, whose tools() are server__tool
```
