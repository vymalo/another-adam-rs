# The egress proxy, the git sandbox and the local stack (2)

| Variable | Meaning | Default |
|---|---|---|
| `RUST_LOG` | log filter; JSON logs on stdout | `info` |

## Git sandbox (`adam-git-sandbox`, `adam-git`)

The server that runs the coder's local `git` where no secret is readable, and the relay that stands in for `git`
(`crates/adam-git-sandbox`, [its README](../../../crates/adam-git-sandbox/README.md)). Both ship in the coder image. The
server reads nothing of the rows above; the coder reads `GIT_SANDBOX_SOCKET` (above). Source:
`crates/adam-git-sandbox/src/config.rs`. Problems are reported all at once (exit 78).

| Variable | Read by | Meaning | Default |
|---|---|---|---|
| `GIT_SANDBOX_LISTEN` | the server | the Unix socket to listen on: an absolute path, made with mode `0600`. A path that exists and is not a socket, or a socket a server answers on, is exit 71; a socket nobody answers on is replaced | required |
| `GIT_SANDBOX_ROOT` | the server | the work volume: an absolute path of an existing directory. A command runs in a directory below it (no link at any component) and nowhere else. It is the coder's `WORKSPACE_ROOT`, at the same path | required |
| `GIT_SANDBOX_GIT` | the server | the `git` to run: an absolute path of an executable file. The server runs this program and no other | the first `git` on `PATH`, found once at startup |
| `GIT_SANDBOX_MAX_COMMANDS` | the server | commands run at once (1 to 4096); the next waits | `64` |
| `RUST_LOG` | the server | log filter; JSON logs on stdout | `info` |
