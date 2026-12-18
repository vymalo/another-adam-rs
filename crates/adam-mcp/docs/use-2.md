# Use (2)

| Item | What |
|---|---|
| `McpServers` | `connect(&McpConfig, &Env, &McpPolicy)`, `tools()` (a `ToolSet`), `names()`, `instructions()` (what the servers said about themselves, bounded and scrubbed: see *Server instructions*), `instructions_by_server()` (the same sections per server, for a host that loads some servers only sometimes), `prompt_commands()` (the prompts as commands: see *Prompts as commands*), `shutdown()`; `Debug` shows server and tool names only |
| `PromptCommand`, `PromptError`, `MAX_SERVER_INSTRUCTIONS_BYTES`, `MAX_INSTRUCTIONS_BYTES` | one prompt of a server as a command (`name()`, `description()`, `argument_hint()`, `server()`, `expand(&[String])`, `expand_text(&str)` for what a person typed), why it could not be expanded (`Invalid` or `Unavailable`), and the limits of the two features (2 KiB a server, 8 KiB in all; how many commands an agent serves is for `adam-service`) |
