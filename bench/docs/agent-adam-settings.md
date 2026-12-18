# The bench: adam's settings

Part of [the agents](the-agents.md). `lib/agents/adam.mjs`, `lib/a2a.mjs`. Settings that already exist; no change to the coder.

| Setting | Value |
|---|---|
| `ALLOWED_REPO_HOSTS`, `ALLOW_LOCAL_REPOS` | `git-server`, `true` (development only; the chart never sets it) |
| `GITHUB_API_URL`, `GITHUB_TOKEN` | the WireMock mock, a dummy |
| `ADAM_AGENT_DIR` | `/etc/adam/agent`, read-only, from the image's revision, **without `mcp.json`**: no GitHub MCP server, as OpenCode has none |
| `WORKSPACE_SWEEP_SECS` | `0`: the worktree stays until it is copied |
| `RUN_ENVIRONMENT`, `DEVCONTAINER_RUNTIME` | `local`, `off`: commands run in the coder's own container, which is the task image |
| `MODEL_WIRE` | the configuration's `wire` (default `responses`; the meter serves all three). OpenCode speaks `chat`. An image that ignores it speaks its own default; on a mismatch the meter answers `404`, so it is never measured as another wire |
| `MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL`, `MODEL_CONTEXT_WINDOW` | the meter's address with the run's token, a dummy, `bench-model`, the configured window. The window keeps the old name (now the deprecated alias of `DEFAULT_MODEL_CONTEXT_WINDOW`, ADR 0088) because the pinned image predates the new one |
| `A2A_BEARER_TOKENS` | a random value for each run |
| `GIT_SANDBOX_SOCKET`, `DEVCONTAINER_DEPLOYMENT_ID` | the git sandbox's socket on the work directory; `bench-slot-N` |
| turn limit | the agent folder's `max_turns` is `limits.steps`, as OpenCode's `steps` |
