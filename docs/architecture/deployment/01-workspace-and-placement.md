# Workspace and placement

The coder keeps a **workspace** per run: `<root>/workspaces/<run>/`, a directory of slots. A slot is a repository's worktree, a scratch project, or a **reference**. A reference is a repository read beside the working one, never written (a pod mounts it read-only) ([References](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#references)). Commands run through the `Environment` port: in the coder's container (`Local`) or a pod of the run's own (`KubeEnvironment`).

A workspace lives on one worker's disk. The deployer picks a **placement** (`adam_host::Placement`, from `WORKSPACE_PLACEMENT`; ADR 0002).

| `WORKSPACE_PLACEMENT` | Worker root | Claims | `WORKER_ID` |
|---|---|---|---|
| `shared` (default) | `WORKSPACE_ROOT`, one volume for all | `ClaimScope::Any` | no |
| `affinity` | `WORKSPACE_ROOT/<WORKER_ID>` | `Pinned` | yes |
| `isolated` | `WORKSPACE_ROOT`, this worker's own volume | `Pinned` | yes |
| `a2a-only` | none | `Any` | refused by `coder` |

A pinned run keeps an **owner** next to its lease, set by the first pinned claim. A run whose owner is gone is stranded: keep worker ids stable, never scale pinned workers in.

The **package caches** (pnpm, cargo) are one deployment-level volume at `/cache`. Every pod that runs toolchains shares it. It is off by default (ADR 0040; chart value `cache`). Installed trees stay in the workspace.

Slots, environment states and the mirror lock: [Workspace and environments](../../reference/workspace-and-environments.md).
