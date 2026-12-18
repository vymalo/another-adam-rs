# Where it sits

The **workspace and code-host layer** of the coder agent, used by
[`adam-coder`](../../../crates/adam-coder/README.md) (and by anything that wants isolated
worktrees). It defines three ports, `GitCredentials`, `CodeHost` and `Environment` (where a run's
processes run, [below](where-a-runs-processes-run-the-environme.md#where-a-runs-processes-run-the-environment-port)), and ships
the implementations that need no network in the same crate (`StaticToken`, `ScopedToken`, `HostScoped`;
`MemoryCodeHost` for tests; `Local`). The GitHub adapter (`GitHub`, `GitHubApp`) is the crate
[`adam-code-host-github`](../../adam-code-host-github/README.md), so this crate compiles neither `reqwest` nor a
TLS provider. Nothing implementation-specific appears in a trait signature. It has no default feature; `test-util`
adds `MemoryCodeHost`. It shells out to the `git` CLI so mirrors, worktrees and
authentication behave like the real tool.
