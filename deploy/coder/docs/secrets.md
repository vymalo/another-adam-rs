# Secrets

| Env | AWS property (default) | Rendered for |
|---|---|---|
| `MODEL_API_KEY` | `adam_coder_model_api_key` | `all`, `worker`; empty with `config.modelAuth` `device` or `injector` |
| `MODEL_BASE_URL` | `model_base_url` (`.modelBaseUrl`) | worker roles, only with `config.modelBaseUrlFromSecret: true` |
| `GITHUB_TOKEN` | `adam_coder_github_token` | `all`, `worker`, with `github.auth: token` (default) |
| `A2A_BEARER_TOKENS` | `adam_coder_a2a_bearer_tokens` (comma-separated) | `all`, `control-plane`: the front with `split`, not the worker |
| `SEARCH_MCP_TOKEN` | `search_mcp_token` (`.searchMcpToken`) | worker roles, only with `mcp.websearch.url` |
| `CONTEXT7_API_KEY` | `context7_api_key` (`.context7ApiKey`) | worker roles, only with `mcp.context7.enabled` |

`MODEL_BASE_URL` is a secret only by choice: the default is the literal `config.modelBaseUrl`.

With `config.role=control-plane` the pod and the `ExternalSecret` have neither `MODEL_API_KEY` nor `GITHUB_TOKEN`, and `externalSecrets.properties.modelApiKey` and `githubToken` may be `null`. For other roles both are `required` (`githubToken` only with `github.auth: token`).

The orchestrator holds one of the bearer tokens; its agent list names the variable it reads it from.

Back to [the chart](../README.md).
