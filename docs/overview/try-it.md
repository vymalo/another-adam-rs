# Try it in five minutes

You need Docker with Compose v2, `curl`, and Rust for the terminal chat. The stack runs on mocks (a scripted model, a fake GitHub, a local git server), so no credential is needed. The first build takes several minutes.

```sh
docker compose --profile app up -d --build --wait
cargo xtask dev chat                                  # the Assistant (:8084)
cargo xtask dev chat http://127.0.0.1:8080            # Adam, the coder; try:
# In http://git-server:8080/local/sandbox.git (base branch main), add hello.txt containing hello.
docker compose --profile app down -v         # stop and forget everything
```

The scripted model gives canned answers. For a real conversation, point the stack at any OpenAI-compatible endpoint. The key stays in your shell:

```sh
export MODEL_BASE_URL=https://your-gateway.example/v1 MODEL=your-model MODEL_API_KEY=...
docker compose -f compose.yaml -f dev/compose.real-model.yaml --profile app up -d --wait
```

Adam still works on the local git server and the mock GitHub, so only the model calls leave your machine.

The full walk-through, with the Painter and your own agent: [Try the agents](../tutorials/try-the-agents.md).
