# ConfigMaps of the chart

| ConfigMap | When | What |
|---|---|---|
| `<release>-config` | always | the settings as one `adam.yaml`, read-only at `/etc/adam/adam.yaml`; `checksum/config` on the pod |
| `<release>-coder-front-config` | `topology: split` | the same, for the front |
| `<release>-coder-mcp` | `mcp.websearch.url` set or `mcp.context7.enabled` | extra MCP servers in the shape of `mcp.json`, named by `ADAM_EXTRA_MCP_FILE`, mounted on worker pods |
| `<release>-coder-model-profiles` | `config.modelProfiles` not empty | `model-profiles.json` (JSON only) at `/etc/adam/model-profiles.json`, named by `MODEL_ALIASES_FILE`, mounted on worker pods |

Back to [the chart](../README.md). Objects: [objects](objects.md).
