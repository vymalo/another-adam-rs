# Try the agents: stop and troubleshoot

Part of [try the agents](../try-the-agents.md).

```sh
docker compose --profile app down          # keep the database and git repositories
docker compose --profile app down -v       # forget everything
```

| You see | Why | Fix |
|---|---|---|
| `no agent card at ...` | the service is not up yet | `docker compose ps`, `docker compose logs agent` (or `coder`) |
| `required variable MODEL ... is missing a value` | the real-model override without its variables | export `MODEL_BASE_URL`, `MODEL`, and a key or `MODEL_AUTH=device` with its issuer |
| every call fails with `Auth` after sign-in | the code was denied or expired, or a renewal was refused | `docker compose --profile app up -d --force-recreate agent` |
| the task fails at once on a real model | wrong endpoint, key or model name | the log says which call failed |
| `404 off_script` | the scripted model got a message it has no script for | expected on the mocks: free conversation needs a real model |

More: [run it locally](../../how-to/run-locally/troubleshooting.md), [the local stack](../../reference/dev-stack.md),
[environment](../../reference/environment.md).
