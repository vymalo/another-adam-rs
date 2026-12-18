# Features and environment

`is_retryable()` (from `Classify`) keeps its meaning: retrying on a **fresh**
agent process may succeed, which holds only for a crashed agent (`Exited`) or a
stalled turn (`Timeout`). A missing binary, bad configuration and a protocol
violation are not retryable. `Spawn` keeps the OS error as its `source` and its
message no longer repeats it, so `adam_error::report` prints the cause once.

## Features and environment

No Cargo features. Runtime configuration is the `AcpCommand` (program,
arguments, working directory, `OPENCODE_CONFIG_CONTENT`); the crate reads no
environment variables itself. The child gets the parent's environment plus
`AcpCommand::env`, unless the command says `.clear_env()`: then it gets only what
`.env` set (the parent still resolves a bare program name on its own `PATH`). A caller that
starts the agent through something that runs it elsewhere (a devcontainer CLI) clears it, so that
nothing of its own environment reaches it.

*Unverified:* how `opencode acp` behaves (which requests it sends, its
configuration keys) is taken from OpenCode's sources as recorded in
adam-rs's study of OpenCode (v1.18.33 and 1.19.0, ADR 0037, from OpenCode's sources), not
re-checked here.
