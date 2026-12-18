# Write an agent: the smallest agent

Part of [write an agent](../write-an-agent.md). `my-agent/agent/instructions.md`:

```markdown
---
name: chat
description: A chat assistant.
card:
  name: Chat
---
Your name is Chat.
In one sentence: I talk things through with you.

Answer in short, plain sentences. If you cannot answer without something from the person, ask for
exactly that with `questions`. Ask everything in one call; when the answer is one of a few options,
give them as options (a short prompt, a label and a description each, one marked recommended) and
never list them in your reply.
```

Serve it:

```sh
ADAM_AGENT_DIR=my-agent DATABASE_URL=postgres://... MODEL_BASE_URL=... MODEL_API_KEY=... MODEL=... \
A2A_BEARER_TOKENS=dev-token PUBLIC_URL=http://127.0.0.1:8080/ cargo run -p adam-agent
```

Or mount it into the slim image `ghcr.io/vymalo/another-adam-rs/agent` (`ADAM_AGENT_DIR=/etc/adam/agent`; [the image](../../../docker/agent/README.md), ADR 0102). Or use the coder image with the entrypoint `adam-agent`, or add a service to `compose.yaml`. Working examples: `dev/agents/assistant/agent`, and `dev/agents/researcher/agent` with an `mcp.json`.