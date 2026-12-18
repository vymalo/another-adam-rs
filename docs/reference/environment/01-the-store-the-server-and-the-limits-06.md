# The store, the server and the limits (6)

| Variable | Meaning | Default |
|---|---|---|
| `MAX_TOOL_CALLS_IN_FLIGHT` | the most tool calls of the whole process that run at the same time, 1 to 256; anything else is exit 78. The per-turn `MAX_PARALLEL_TOOL_CALLS` sits inside it (ADR 0065). A call waits up to a minute for a seat and then runs anyway with a warning: a run never fails because a slot was busy | `4` |
| `MAX_MODEL_CALLS` | the most model calls in flight in the process, 1 to 64; anything else is exit 78 (ADR 0065). A call that waits five seconds for a seat parks the run at the refusal's `retry_after` | `2` |
| `MAX_PROCESSES` | the most processes of the whole process at once, 1 to 256; anything else is exit 78. A command takes a seat of this pool and waits up to a minute for one; past that the tool reports a retryable `RateLimited` error and the run tries again, so a busy pool never fails a run (ADR 0065). `adam-coder` governs `run`, `run_command`, the checks, **background commands and language servers**: each holds its seat until it and its descendants are gone, so `BACKGROUND_COMMANDS_MAX` and `LANGUAGE_SERVERS_MAX` count inside this pool. Chart: `config.maxProcesses` | `4` |
| `MAX_GIT_PROCESSES` | the most git processes at once, 1 to 64; anything else is exit 78. Every git of a worker that runs in its own container (not in the git sandbox) takes a seat and waits up to a minute; past it the tool reports a retryable `RateLimited` error. Chart: `config.maxGitProcesses` | `2` |
