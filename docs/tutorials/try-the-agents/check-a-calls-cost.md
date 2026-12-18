# Try the agents: check what a model call cost

Part of [try the agents](../try-the-agents.md).

```sh
dev/gateway-usage-check.sh
```

The Assistant answers one message with `usage/v1` and `reasoning/v1` activated. The script prints adam's report per model call: call id, input, output and total. It adds reasoning and cached counts when the provider gave them, the context window and the reasoning level named. It then shows what to compare in the gateway's own usage log. It runs green on the mocks.

Against a real deployment (the key comes from the environment and is never printed):

```sh
GATEWAY_URL=https://<the deployment's gateway> GATEWAY_KEY=... \
MODEL=deepseek-v4.1-flash EFFORT=high dev/gateway-usage-check.sh
```

With both set, the script makes **one** direct call to the gateway with the same model and effort and prints the
gateway's `usage` beside adam's. That answers ANR-75: are `cached_tokens` and `reasoning_tokens` returned, and do the
counts agree? `EFFORT` must be a level the agent's card lists; a model with no profile lists no `reasoning/v1`, and the
script says so.
