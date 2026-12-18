# adam-workspace

Per-run git worktrees, push and pull requests for coding agents. git is the durable artifact: a run's result is a
pushed branch and a pull request. A run's workspace holds several repositories and scratch projects.

The **workspace and code-host layer** of the coder agent, used by [`adam-coder`](../adam-coder/README.md) and anything
that wants isolated worktrees. It defines three ports, `GitCredentials`, `CodeHost` and `Environment`, and ships the
implementations that need no network: `StaticToken`, `ScopedToken`, `HostScoped`, `MemoryCodeHost` (tests), `Local`.
The GitHub adapter is [`adam-code-host-github`](../adam-code-host-github/README.md), so this crate compiles neither
`reqwest` nor a TLS provider. No implementation detail appears in a trait signature.

No default feature; `test-util` adds `MemoryCodeHost`. It shells out to the `git` CLI, so behaviour is the real tool's.

## Pages

- [The environment port](docs/environment.md) · [its rules](docs/environment-rules.md) · [release and seal](docs/environment-release.md) ·
  [images and `devcontainer.json`](docs/devcontainer.md) · [lifecycle and variables](docs/lifecycle.md)
- [A mirror for each person](docs/mirrors.md)
- [A slot's directory per platform](docs/slot-dir.md) · [disk and cache](docs/slot-disk.md) ·
  [the rest of the platform differences](docs/platform.md)
- [Errors](docs/errors.md)

Older sections: [last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md).
