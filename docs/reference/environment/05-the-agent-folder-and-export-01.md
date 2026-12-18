# Environment variables: the agent folder and export

One part of the [environment variables](../environment.md) reference.

## Agent folder (both binaries)

| Variable | Meaning | Default |
|---|---|---|
| `ADAM_PROFILE` | the profile of `adam-agent`: `chat` or `coder` ([the profiles](../../../bin/adam-agent/README.md#profiles)). Read from the environment before the configuration file, and has no key; any other value is exit 78, and so is a setting that belongs only to the other profile | `chat` |
| `ADAM_AGENT_DIR` | the folder of `agent/` files, read once at startup by every role; must exist (else exit 78). Required by the `chat` profile | `coder`: its embedded copy |
| `ADAM_EXTRA_MCP_FILE` | a file of extra MCP servers in the shape of `mcp.json`, **added** to the agent's own (a name clash is exit 78) | unset |
| `ADAM_REFERENCES_FILE` | `coder` profile, roles that run workers: a file `{"references": [{"name", "url", "branch"?, "description"}]}` of repositories the coder may **read** beside the one it works on and never write, **added** to the `references:` of the agent's files; it must be an existing file of valid references whose addresses the workspaces' policy accepts (an allowed host, an owner a GitHub App acts for), and a name the agent already declares is exit 78. See [References](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#references) | unset |
