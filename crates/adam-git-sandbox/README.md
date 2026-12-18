# adam-git-sandbox

Runs the coder's local `git` **where no secret is readable**.

`git` runs what a repository's config names (`filter.<x>.clean`, `textconv`, an embedded repository's config). A run writes those repositories, and git cannot turn this off. So the command runs where nothing secret exists: this crate's server, in a container with no Secret volume, secret variable or service-account token.

| Part | What |
|---|---|
| `adam-git-sandbox` | the **server**: runs its own `git` once per socket connection |
| `adam-git` | the **relay**: stands in for `git` and exits with git's code |
| library | protocol, allow-list, directory check, server, and the **client** [`adam-workspace`](../adam-workspace/README.md) uses |

**Off unless `GIT_SANDBOX_SOCKET` is set** in the coder. Which commands go where: [`adam-workspace`](../adam-workspace/README.md). ADR 0041.

```sh
GIT_SANDBOX_LISTEN=/run/git/git.sock GIT_SANDBOX_ROOT=/work adam-git-sandbox &
GIT_SANDBOX_SOCKET=/run/git/git.sock adam-git -C /work/workspaces/run/slot status --porcelain
```

![a command from request to exit frame](docs/command.svg)

A command **never outlives its connection**: when git exits, the client leaves or SIGTERM comes, the server kills git's process group.

- [Protocol](docs/protocol.md), [a command](docs/command.md), [environment](docs/environment.md)
- [Platforms](docs/platforms.md), [Windows](docs/windows.md)

Variables, exit codes and logs: [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-git-sandbox/README.md).
