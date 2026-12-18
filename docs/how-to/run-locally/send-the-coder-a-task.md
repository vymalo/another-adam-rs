# Run locally: send the coder a task

Part of [run it locally](../run-locally.md).

```sh
curl -N http://127.0.0.1:8080/ \
  -H 'Authorization: Bearer dev-token' -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":"1","method":"SendStreamingMessage","params":{"message":{
        "messageId":"m1","role":"ROLE_USER","parts":[{"text":
        "In http://git-server:8080/local/sandbox.git (base branch main), add hello.txt containing hello."}]}}}'
```

An SSE stream of updates, steps and artifacts ends in `TASK_STATE_COMPLETED` with a `pull_request` artifact. The model is scripted, so the order is fixed. The coder prepares a worktree and asks the mock GitHub MCP for branches. It writes `hello.txt`, runs the checks and pushes a branch. It opens a pull request on the mock GitHub.

The agent card is at `/.well-known/agent-card.json`, public like `/healthz`. Swagger UI is at `/docs`: **Authorize**
with the token.

From a terminal: `dev/chat.sh` (the general agent) or `dev/chat.sh http://127.0.0.1:8080` (the coder). It keeps one
conversation and prints steps and the answer. For a real model add `-f dev/compose.real-model.yaml`:
[try the agents](../../tutorials/try-the-agents.md).

Other scenarios (a scratch project, a second repository, a repository created on request, a GitHub App) are scripts:
[testing](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/testing.md#end-to-end-scenarios). A run's commands run in the coder's container; on
Kubernetes a repository's environment is a run pod of its image (ADR 0052).
