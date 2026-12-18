# adam-host: placement

`Placement` says where a run's files live and whether a run stays on one worker. The deployer chooses. The host reads its own variable (`adam-coder`: `WORKSPACE_PLACEMENT`) and calls `Placement::from_optional`. It is closed, like `Role` (ADR 0002).

| Placement | Meaning | `pins_runs()` | `needs_workspace()` |
|---|---|---|---|
| `shared` (default) | one volume every worker mounts; any worker may resume any run | no | yes |
| `affinity` | only the worker that first claimed a run steps it; each worker owns a folder under the root | yes | yes |
| `isolated` | as `affinity`, with a volume of the worker's own | yes | yes |
| `a2a-only` | no workspace; agents only call remote agents | no | no |

Names: `shared`, `affinity`, `isolated`, `a2a-only`. `None` or blank gives `Shared`. `ParsePlacementError` is `Invalid`.

This crate does not touch the store. The host maps `pins_runs()` to `ClaimScope::Pinned` ([`adam-core`](../../adam-core/README.md)) and `needs_workspace()` to "build a workspace root or not". A pinning worker needs a stable worker id.
