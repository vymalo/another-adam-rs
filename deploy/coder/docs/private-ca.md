# A private CA for the MCP servers and the thread tools

`mcp.caConfigMap.name` (default empty) names a ConfigMap of the release's namespace. Its key `mcp.caConfigMap.key` (default `ca.pem`) is mounted read-only at `/etc/adam/ca/<key>` on every agent pod. The chart renders `MCP_CA_FILE` with that path. adam then trusts it for MCP servers and the thread-tools endpoint, beside the default roots.

Put the public certificate only, never a key. `config.extraEnv` may not set `MCP_CA_FILE` beside it. Empty: nothing is mounted or rendered.

Back to [the chart](../README.md).
