# The supervisor

| Placement | Meaning | `pins_runs()` | `needs_workspace()` |
|---|---|---|---|
| `shared` (default) | one volume that every worker mounts; any worker may resume any run | no | yes |
| `affinity` | a run is stepped only by the worker that first claimed it; each worker owns a folder under the root | yes | yes |
| `isolated` | as `affinity`, and the worker's root is a volume of its own | yes | yes |
| `a2a-only` | no workspace; the host's agents only call remote agents | no | no |

This crate does not touch the store. A host maps `pins_runs()` to `ClaimScope::Pinned`
([`adam-core`](../../adam-core/README.md)) and `needs_workspace()` to "build a workspace root or
not". A pinning worker needs a stable worker id. See
ADR 0002.

## The supervisor

A component is an async closure: `FnOnce(CancellationToken) -> impl Future<Output = Result<(),
BoxError>> + Send + 'static`. The host registers **all** its components, whatever the role.
`run` starts only those that match:

| Registered with | Runs when |
|---|---|
| `.control_plane(name, f)` | `role.runs_control_plane()` |
| `.worker(name, f)` | `role.runs_workers()` |

If nothing matches, `run` returns `HostError::NothingToRun` at once.
