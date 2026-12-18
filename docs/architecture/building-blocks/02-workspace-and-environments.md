# The workspace and its environments

| Crate | What it is |
|---|---|
| `adam-workspace` | Git workspaces and the `CodeHost`, `GitCredentials`, `Environment` and `Confine` ports. It compiles no HTTP client. |
| `adam-code-host-github` | `GitHub`, the `CodeHost` over the GitHub REST API; `GitHubApp`, the `GitCredentials` of an App installation. |
| `adam-code-tools` | The file and command tools as a library (ADR 0047), moving out of the coder in steps. |
| `adam-git-sandbox` | Server `adam-git-sandbox` and relay `adam-git`. Git commands that carry no credential run in a container with no secret, because git runs what a repository's configuration names. Off unless `GIT_SANDBOX_SOCKET` is set ([chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-git-sandbox)). |
| `adam-lsp` | The coder's language-server client: server table, JSON-RPC, per-run registry. The three LSP tools stay in `adam-coder`. |
| `adam-env-kubernetes` | `KubeEnvironment`: run pods as the `Environment`; ships the `adam-kube-exec` binary. |
| `adam-acp` | An Agent Client Protocol client that drives a coding agent over stdio, first `opencode acp`. No crate depends on it yet. |

Users: `adam-coder` uses the workspace, host, tools, LSP and Kubernetes crates; `adam-engine` uses the tools.
