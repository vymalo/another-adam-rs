# Try the agents: on a real model

Part of [try the agents](../try-the-agents.md).

Point both agents at an OpenAI-compatible endpoint with a model that can call tools. The key comes from your
environment, never from a file of this repository.

```sh
export MODEL_BASE_URL=https://your-gateway.example/v1 MODEL=your-model
export MODEL_API_KEY=...                   # from your shell or password manager
docker compose -f compose.yaml -f dev/compose.real-model.yaml --profile app up -d --wait
cargo xtask dev chat
```

**Sign-in instead of a key** (an OAuth 2.0 issuer with the device grant): set `MODEL_AUTH=device` and the issuer, no
key. Each agent asks for its own code: open the link in its log line and allow it. The token renews itself; a restart
asks again.

```sh
export MODEL_AUTH=device MODEL_OAUTH_ISSUER=https://your-issuer.example MODEL_OAUTH_CLIENT_ID=your-client
docker compose -f compose.yaml -f dev/compose.real-model.yaml --profile app up -d --wait
docker compose logs agent coder | grep "sign in"   # one code and link per agent
```

[`dev/compose.real-model.yaml`](../../../dev/compose.real-model.yaml) changes only the model. Adam still pushes to the local git server and opens pull requests on the mock GitHub. The Painter keeps its mock images. Try a function with a test, a fix to the sandbox's failing check, a follow-up ("now rename it"), or a question with options. Without the override you are back on the mocks.