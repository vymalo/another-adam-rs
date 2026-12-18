# Placement: which worker holds a run's files

A run moves between workers at every step: a `Continue` is committed, the lease released, and the next claim may go to any
worker. The coder keeps a workspace per run under a local root, so with two workers on two disks a run can land where it has
no workspace. Nothing fails: `prepare_workspace` clones again, a longer branch name is taken, the run notes are gone, and a
**second pull request** is opened.

So the deployer chooses a placement (ADR 0002), the closed enum `adam_host::Placement`, from `WORKSPACE_PLACEMENT`:

| `WORKSPACE_PLACEMENT` | Worker root | Claims | Needs `WORKER_ID` |
|---|---|---|---|
| `shared` (default) | `WORKSPACE_ROOT`, one volume for all workers | `ClaimScope::Any` | no |
| `affinity` | `WORKSPACE_ROOT/<WORKER_ID>` | `ClaimScope::Pinned` | yes |
| `isolated` | `WORKSPACE_ROOT`, a volume of this worker only | `ClaimScope::Pinned` | yes |
| `a2a-only` | none | `Any` | refused by the `coder` profile (its tools need a workspace) |

`serve` maps `Placement::pins_runs()` to `RuntimeOptions::claim_scope`.

- **`shared` needs the mirror lock.** Several worker processes on one volume would otherwise fail in git with "could not
  lock". `adam-workspace` holds an exclusive `flock` on `<mirror>.lock` (`crates/adam-workspace/src/workspace.rs`,
  `lock_mirror`). *Unverified:* `flock` on NFS and Longhorn RWX.
- **`a2a-only`** is for hosts whose agents only call remote agents, such as the orchestrator.
