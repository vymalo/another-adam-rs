# Overview (3)

| | What |
|---|---|
| `adam-git-sandbox` | the **server**: listens on a Unix socket, runs the one `git` it resolved at startup for each connection, and streams the output back |
| `adam-git` | the **relay**: stands in for `git`; sends its arguments, its directory, the variables the sandbox allows and its input over the socket, and ends with git's exit code. It never runs git itself |
| `adam_git_sandbox` (the library) | the protocol, the environment allow-list, the directory check, the server and the **client** that [`adam-workspace`](../../adam-workspace/README.md) uses in its own process |

The server's binary composes the process's subscriber with `adam_otel::init(filter)`: the JSON log layer, and the
OTel layer beside it when `OTEL_EXPORTER_OTLP_ENDPOINT` is set (ADR 0075).

It is **off unless the socket is configured** (`GIT_SANDBOX_SOCKET` in the coder). Which commands go where, and why a
command that carries a token never does, is in [`adam-workspace`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-workspace/README.md#where-git-runs-the-git-sandbox);
the decision is ADR 0041 (open decision 6, issue
[#118](https://github.com/vymalo/another-adam-rs/issues/118)).
