# Get started: a folder agent answers in minutes

One success: the local stack up, a folder agent served, one message over A2A, its answer. `cargo xtask dev e2e agent` runs these
commands in CI.

Needs Docker with Compose v2, `curl`, `jq`, about 3 GB of disk, and ports 8084 (agent) and 5432 (Postgres) free.

```sh
docker compose --profile app up -d --build --wait postgres mock-openai agent   # 1. start
curl -s http://127.0.0.1:8084/.well-known/agent-card.json | jq -r '.name, .skills[].id'   # 2. the card
```

`--build` builds the image once; `--wait` returns when the agent answers. It serves `dev/agents/assistant/agent` with the scripted `mock-assistant`: no key, no network. You see
`Assistant` and `conversation`. The card is public; the calls are not.

```sh
curl -sN http://127.0.0.1:8084/ \
  -H 'Authorization: Bearer dev-token' -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"SendStreamingMessage","params":{"message":{"messageId":"first-1","role":"ROLE_USER","parts":[{"text":"hi"}]}}}' \
  | sed -n 's/^data: //p' \
  | jq -r 'select(.result.statusUpdate.status.state == "TASK_STATE_COMPLETED") | [.. | .text? // empty] | join(" ")'
docker compose --profile app down                                              # 4. stop
```

The answer is the greeting the folder's persona asks for. Without the token the call is refused.

Next: [run it locally](../how-to/run-locally.md), [try the agents](try-the-agents.md),
[write your own agent](../how-to/write-an-agent.md), [run the coder](../how-to/deploy-the-coder.md),
[embed adam](../how-to/embed-adam.md).
