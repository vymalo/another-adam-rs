# The bench: agent pins and the two arms

Part of [the agents](the-agents.md). `bench/pins.json` pins the agents; `bench/compose.yaml` names the same coder image, and a test holds them equal.

| Pin | Value |
|---|---|
| coder image | `ghcr.io/vymalo/another-adam-rs/coder:sha-f6824bb@sha256:1c1d…60c9`, revision `f6824bb97684…`. *Verified 2026-11-29* by an anonymous manifest request to `ghcr.io` for main `f6824bb` (ADR 0097 W2) |
| OpenCode V2 | `@opencode/cli` 2.3.0, platform package `@opencode/cli-linux-x64`, integrity `sha512-8T3K…FFg==`. *Verified 2026-11-17* on `registry.npmjs.org`: the newest 2.x at least three days old. The integrity is of the mounted tarball. It holds `package/bin/opencode`, a 250 MB native executable |

|  | adam-coder | OpenCode |
|---|---|---|
| Runs in | a coder container of the task image (`RUN_ENVIRONMENT=local`), binaries and agent folder read-only | a container of the task image |
| Working copy | its worktree `/work/workspaces/<run>/<slot>` of the base on the git server (this run's own repository) | a clone of the same base at `/work/workspaces/oc-<run>-a<n>/<slot>` |
| Statement | one line (`In <repository> (base branch main), do this task:`) and the statement | the statement, byte for byte, on stdin |
| Network | the slot's: the meter, the git server, postgres and the mock | the slot's, plus the shared services |
| Ends | polling `GetTask` every 10 s | the container's status, or the time limit |
| Usage it reports | `usage/v1` totals of the task | `step_finish` events and `opencode session export` |


