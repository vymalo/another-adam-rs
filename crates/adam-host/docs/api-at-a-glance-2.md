# API at a glance (2)

| `Host` (feature `supervisor`) | `Host::new(role).control_plane(name, f).worker(name, f).control_plane_drain(..).worker_grace(..).run(shutdown)` |
| `Health` (feature `supervisor`) | `host.health()`: `ready()` and `shutting_down()`. Data only |
| `HostError` (feature `supervisor`) | `Stopped`, `Panicked`, `EndedEarly`, `NothingToRun`. `#[non_exhaustive]`; `Classify` gives `Internal` |

### Why `Role` is closed

A new role must be a compile error in every host that matches on it. Then each host decides
what the new role runs, and none of them runs it by accident. A host that only asks
`runs_control_plane()` and `runs_workers()` needs no change. See
ADR 0001.

### Placement

Where the files of a run live, and whether a run stays on one worker. The deployer chooses; the
host reads the choice from its own variable (`adam-coder`: `WORKSPACE_PLACEMENT`) and passes it to
`Placement::from_optional`, like `Role`. `FromStr` trims and ignores ASCII case, and `Display`
equals `as_str()`. Like `Role`, it is closed on purpose.
