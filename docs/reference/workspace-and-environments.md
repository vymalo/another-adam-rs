# Workspace, placement and environments

Where a run's files live and where its processes run. This is the coder's side of the platform; the
overview is in [Architecture](../architecture/07-deployment-view.md#where-a-runs-files-and-processes-live). Code:
`crates/adam-workspace` (workspaces, `Environment`, credentials), `crates/adam-code-host-github` (the GitHub `CodeHost` and App credentials), `crates/adam-env-kubernetes`,
`crates/adam-host` (`Placement`), `crates/adam-coder`.

## Placement: which worker holds a run's files

A run moves between workers at every step: a `Continue` is committed, the lease is released, and the next
claim may go to any worker. The coder keeps a workspace per run under a local root, so with two workers on
two disks a run can land on a worker that has no workspace for it. Nothing fails: `prepare_workspace`
clones again, a longer branch name is taken, the run notes are gone, and a **second pull request** is
opened. The deployer therefore chooses a placement ([ADR 0002](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0002-workspace-placement.md)),
the closed enum `adam_host::Placement`, read from `WORKSPACE_PLACEMENT`:

| `WORKSPACE_PLACEMENT` | Worker root | Claims | Needs `WORKER_ID` |
|---|---|---|---|
| `shared` (default) | `WORKSPACE_ROOT`, one volume for all workers | `ClaimScope::Any` | no |
| `affinity` | `WORKSPACE_ROOT/<WORKER_ID>` | `ClaimScope::Pinned` | yes |
| `isolated` | `WORKSPACE_ROOT`, a volume of this worker only | `ClaimScope::Pinned` | yes |
| `a2a-only` | none | `Any` | refused by the `coder` profile (its tools need a workspace) |

`serve` maps `Placement::pins_runs()` to `RuntimeOptions::claim_scope`. The store keeps the **owner** of a
run beside its lease (`runs.owner`), set by the first pinned claim and never cleared by a release or a commit.

```mermaid
sequenceDiagram
    autonumber
    participant W1 as worker w1 (Pinned)
    participant DB as Store
    participant W2 as worker w2 (Pinned)

    W1->>DB: claim_due(agents, w1, Pinned, now, ttl, limit)
    DB-->>W1: lease on run R, owner of R was unset and is now w1
    W1->>DB: commit_run(R, version, next state)
    W1->>DB: release_lease(R, w1)
    W2->>DB: claim_due(agents, w2, Pinned, now, ttl, limit)
    DB-->>W2: no lease: R is owned by w1
    W1->>DB: claim_due(agents, w1, Pinned, now, ttl, limit)
    DB-->>W1: lease on run R again
```

```mermaid
stateDiagram-v2
    [*] --> Unowned: create_run
    Unowned --> Unowned: claim_due with Any (owner ignored)
    Unowned --> Owned: first claim_due with Pinned, owner = that worker
    Owned --> Owned: claim_due by the owner, or with Any
    Owned --> Owned: claim_due with Pinned by another worker, once the owner's lease ran out (owner = that worker)
    Owned --> Owned: commit_run, release_lease (owner kept)
    Unowned --> [*]: purge_finished
    Owned --> [*]: purge_finished
```

* **A pinned run whose owner is gone is adopted.** A lease that ran out means the owner did not renew or
  release it, so the next pinned claim takes the run and becomes its owner. The new owner does not have the
  old one's files. Keep worker ids stable so a restart does not cost a run its workspace.
* **`shared` needs the mirror lock.** Several worker processes on one volume would otherwise fail in git
  with "could not lock". `adam-workspace` holds an exclusive `flock` on `<mirror>.lock`
  (`crates/adam-workspace/src/workspace.rs`, `lock_mirror`). *Unverified:* `flock` on NFS and Longhorn RWX.
* **`a2a-only`** is for hosts whose agents only call remote agents, such as the orchestrator.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md):

- [A run's workspace](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#a-runs-workspace)
- [Environments: where a run's processes run](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#environments-where-a-runs-processes-run)
