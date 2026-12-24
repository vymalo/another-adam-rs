# Try the agents: start and chat

Part of [try the agents](../try-the-agents.md).

```sh
docker compose --profile app up -d --build --wait
cargo xtask dev chat                    # the Assistant on :8084; /new, /quit
cargo xtask dev chat http://127.0.0.1:8080   # Adam, the coder
```

| Agent | Binary | Where | What it is |
|---|---|---|---|
| **Assistant** | `adam-agent` on [`dev/agents/assistant`](../../../dev/agents/assistant/agent/instructions.md) | `:8084` | chat only: answers, asks when it needs more, no tools but the screen's |
| **Adam** | `adam-coder` | `:8080` | answers, and takes a coding task to a checked pull request (local git server, mock GitHub) |

Every agent has a card at `/.well-known/agent-card.json` and Swagger UI at `/docs` (**Authorize**, paste `dev-token`,
the stack's dummy: never reuse it). On the mocks the Assistant only greets you.

Give Adam a task:

```text
you: In http://git-server:8080/local/sandbox.git (base branch main), add hello.txt containing hello.
```

Lines starting with `·` are steps. The task ends with a `branch` and a `pull_request` artifact. The branch is on the local git server (`git clone http://127.0.0.1:8083/local/sandbox.git`) and the pull request on the mock GitHub.