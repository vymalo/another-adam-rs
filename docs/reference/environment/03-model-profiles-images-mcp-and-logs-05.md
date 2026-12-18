# Model profiles, images, mcp servers and logs (5)

| Variable | Meaning | Default |
|---|---|---|
| `MCP_CA_FILE` | a PEM file of certificates trusted for the MCP servers and the thread-tools endpoint, beside the default roots; for an `https` server in the cluster whose certificate a private CA signed, so `MCP_ALLOW_INSECURE` stays off. Not for the model endpoint (`MODEL_CA_FILE`). In a deployment the CA is a ConfigMap mounted outside the agent folder, at `/etc/adam/ca/ca.pem`. A file that cannot be read, is not PEM or holds no certificate is exit 78 | unset: the default roots |
| `MCP_ALLOW_URL_VARS` | allow `${VAR}` in a server `url` (the SDK logs URLs) | `false` |
| `MCP_MAX_CALL_SECS` | the longest one MCP server is waited for, a call and a connection each: what `timeoutSecs` and `connectTimeoutSecs` ask for and the defaults (60 s and 30 s) are lowered to it, and a value the file asks for is at least 1 s (1 to 86400); a larger value is lowered to it with a warning at startup ([`mcp.json`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#timeouts-instructions-and-prompts)) | `900` |
| `THREAD_TOOLS_MAX_CALL_SECS` | longest wait for a thread-tool call (1 to 86400) | `3600` |
| `RUST_LOG` | log filter; JSON logs on stdout; replaces the default whole | `info,rmcp=warn` |
