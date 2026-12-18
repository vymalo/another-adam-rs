# The coder (2)

| Variable | Meaning | Default |
|---|---|---|
| `ALLOW_COMMANDS_NEXT_TO_SECRETS` | roles that run workers: `true` accepts, `false` refuses at startup (**exit 78**), a GitHub App whose key is a **file** (`GITHUB_APP_PRIVATE_KEY_PATH`) while the commands of a run run in the coder's own container (`RUN_ENVIRONMENT=local`): a command can read the key, mint installation tokens and act as the App at any access tier. Accepted, the coder still logs a warning. Not needed with `RUN_ENVIRONMENT=kubernetes`, an inline key or a token. `true`/`1`/`false`/`0`; anything else is exit 78. [Upgrade note](../../how-to/deploy-the-coder.md#upgrading-an-app-deployment) | `false` |
| `ALLOWED_REPO_HOSTS` | hosts repositories may live on (`name` or `name:port`); the token is scoped to them; the first is what `owner/name` means | `github.com` |
| `GITHUB_API_URL` | GitHub REST API root (Enterprise: `https://<host>/api/v3`) | `https://api.github.com` |
| `GITHUB_MCP_URL` | origin of the GitHub MCP server (the sidecar); no credentials | `http://127.0.0.1:8082` |
| `CREATE_REPO_OWNERS` | owners `create_repository` may create for, after the person agrees (not under the `bypass` access tier). A list restricts to exactly these. Empty: a GitHub App that names its accounts (a pin, or `GITHUB_APP_OWNERS` as a list, **not** `*`) creates for them, a token creates nothing (the tool is off) | empty |
