# Overrides

| File | What it adds |
|---|---|
| `dev/compose.github-app.yaml` | the coder as a **GitHub App**. An init service makes a throwaway RSA key into a volume (none committed); `GITHUB_TOKEN` is off; the coder gets `GITHUB_APP_ID`, `GITHUB_APP_OWNERS` (`local,scratch,other-org`, no pin), `GITHUB_APP_PRIVATE_KEY_PATH` and `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` (the stack runs commands in the coder's container beside a key file, which the coder otherwise refuses with exit 78). It finds each owner's installation at `mock-github` (every owner on 67890, `other-org` on 67891), trades its JWT and uses the installation token for `git`, REST and MCP. WireMock cannot check an RS256 signature: that is `cargo test -p adam-workspace --test github_app` |
| `dev/compose.real-model.yaml` | the `agent` and the `coder` on a **real model**. `MODEL_BASE_URL` and `MODEL` come from your shell (required), with `MODEL_API_KEY` or `MODEL_AUTH=device` plus `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID` (each service signs in itself; the code is in its log). `DEFAULT_MODEL_CONTEXT_WINDOW` defaults to `131072`. The coder still uses `mock-github`, `mock-github-mcp`, `git-server`; the painter `mock-image-mcp`. The key is never in a file; `docker compose config` prints it, so do not paste that output. [Try the agents](../../tutorials/try-the-agents.md#6-on-a-real-model) |

No override gives a run an environment of its own: here the coder's commands run in its container. A repository's own
environment is a run pod of the image its `devcontainer.json` names, on Kubernetes (ADR 0052).
