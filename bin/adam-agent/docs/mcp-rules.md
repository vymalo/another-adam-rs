# Rules for MCP servers

- **Non-dumpable process.** At startup `adam-agent` calls `adam_service::harden::make_non_dumpable` (`prctl(PR_SET_DUMPABLE, 0)`, Linux), as the coder does. Without it, a `stdio` server of the same user could read `/proc/<pid>/environ` and get the model key and database URL. A failure is a warning.
- **Variables in `headers`.** `${SEARCH_TOKEN}` and `${VAR:-default}` read the environment. Put credentials there. Unset with no default: exit 78 naming the variable, never its value.
- **Variables in a `url`** need `MCP_ALLOW_URL_VARS=true`. The client logs the URL it dials, so a secret there would reach the logs. Use it for URLs that are not secrets.
- **Which kinds are allowed** is the deployment's, not the file's:

| Server | Needs |
|---|---|
| `https`, loopback | nothing |
| local process (`command`) | `MCP_ALLOW_STDIO=true` |
| plain `http` to another machine | `MCP_ALLOW_INSECURE=true` (development only) |
| `https` with a private CA | `MCP_CA_FILE` (PEM), as for the thread tools in the cluster |
| `type: sse` | not supported |

Back to [adam-agent](../README.md).
