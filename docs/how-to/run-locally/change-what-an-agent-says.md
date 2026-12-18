# Run locally: change what an agent says

Part of [run it locally](../run-locally.md).

Both agents read their folder once, at startup, from `ADAM_AGENT_DIR`. Compose mounts `crates/adam-coder/agent` for
the coder and `dev/agents/assistant/agent` for the general agent, read-only. Edit `instructions.md`, or copy the folder
and set `CODER_AGENT_DIR` or `AGENT_FOLDER`, then restart without a rebuild:

```sh
docker compose --profile app up -d coder        # recreated, reads the folder again
```

The startup log has one `agent files` line (`source=folder`, path, digest). A mistake stops the container with exit 78
and every finding as `path:line: error: ...`. The folder must be readable by uid 10001 (`chmod -R a+rX`). A new agent
is a folder and about twelve lines of `compose.yaml` ([write an agent](../write-an-agent.md)).
