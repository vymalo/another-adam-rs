# Embed: not there yet

Part of [embed adam in an application](../embed-in-an-app.md).

* **Reading a file an agent made**: `RunInfo` carries no artifacts yet, and an event withholds a file's bytes.
* **MCP servers** run only when the host allows them: build with the feature `mcp` ([how](../embed-with-mcp-servers.md)).
* **Remote (`a2a:`) subagents** are refused unless you turn on the Cargo feature `remote` of `adam-engine`, which brings
  the A2A client, an HTTP client and TLS. The bearer of `auth: bearer:VAR` comes from `EngineBuilder::secrets`; a
  missing one refuses `start`. Plain `http` to a host that is not this machine is refused unless you call
  `EngineBuilder::allow_insecure_remotes(true)`.

For an AI assistant, use the `adam-embed` skill (`npx skills add vymalo/another-adam-rs --skill adam-embed`).
