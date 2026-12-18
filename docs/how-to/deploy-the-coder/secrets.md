# Deploy the coder: secrets

Part of [deploy the coder](../deploy-the-coder.md).

Nothing secret is in values or in git.

| Variable | AWS property (default) | For |
|---|---|---|
| `MODEL_API_KEY` | `adam_coder_model_api_key` | worker roles; empty with `modelAuth: device`, `injector` or `leaf` |
| `GITHUB_TOKEN` | `adam_coder_github_token` | workers, with `github.auth: token` (default) |
| `A2A_BEARER_TOKENS` | `adam_coder_a2a_bearer_tokens` (comma-separated) | roles that serve A2A |
| `MODEL_BASE_URL` | `model_base_url` | only with `config.modelBaseUrlFromSecret: true` |

Create an AWS property **before** you turn on an option that reads it: a missing one fails the whole
`ExternalSecret` sync. With a GitHub App there is no `GITHUB_TOKEN`: you make the Secret that holds the App's key
(`private-key.pem`) and name it in `github.app.privateKeySecret`. The chart never holds it. The orchestrator
holds one bearer token.
