# The bench: stack services and host containers

Part of [the stack](the-stack.md).

| Service | What |
|---|---|
| `postgres`, `mock-github`, `git-server` | the coders' databases (one per slot); the WireMock mock that makes `open_pull_request` succeed; the dev git server |
| `gitbox-1`, `gitbox-2` | `adam-git-sandbox`: no network, no secret, a read-only root, an in-memory 64 MB `/tmp`, the slot's work directory. The coder's git runs there (`GIT_SANDBOX_SOCKET`), so repository configuration cannot read a secret or reach the network |
| `meter-1`, `meter-2` | TCP relays with one fixed target, the harness's meter on the host |
| `pub-coder-1`, `pub-coder-2`, `pub-git` | TCP relays that publish a coder's A2A port and the git server on the loopback |
| `pusher-1`, `pusher-2` | one-shot containers that put a run's base on the git server: no secret, a read-only root. The scratch repository it builds (2 GB for a large base) is `pusher-scratch` in the slot's work directory, on disk, never a tmpfs (a 256 MB `/tmp` filled up for element-web). Its 16 MB `/tmp` holds only the git configuration |

The coder, the OpenCode arm and the grading are **host containers** the harness starts with `docker run`:

* the coder, from the task image, with `--env-file` (mode 0600), `--user 10001:10001`, the runtime's limits, its binaries and agent folder read-only, `RUN_ENVIRONMENT=local`;
* the OpenCode arm and the grading, from the task image, with the work directory at `/work`.

Both agents join the slot's network. `pub-coder-N` publishes the coder's A2A port on the loopback.
