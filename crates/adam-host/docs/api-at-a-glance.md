# API at a glance

| Item | What |
|---|---|
| `Role` | `All` (default), `ControlPlane`, `Worker`. Closed: no `#[non_exhaustive]` |
| `Role::VALUES`, `as_str()` | every role, and its name: `all`, `control-plane`, `worker` |
| `runs_control_plane()`, `runs_workers()` | what a role runs. `All` runs both |
| `Role::from_optional(Option<&str>)` | `None` or blank gives `All`; anything else must be a name |
| `FromStr`, `Display` | `FromStr` trims and ignores ASCII case; exact names only, no aliases. `Display` equals `as_str()` and round-trips |
| `ParseRoleError { input }` | the message lists the accepted values; `Classify` gives `Invalid` |
| `Placement` | `Shared` (default), `Affinity`, `Isolated`, `A2aOnly`. Closed: no `#[non_exhaustive]` |
| `Placement::VALUES`, `as_str()` | every placement, and its name: `shared`, `affinity`, `isolated`, `a2a-only` |
| `pins_runs()`, `needs_workspace()` | `Affinity` and `Isolated` pin runs to a worker; every placement but `A2aOnly` needs a workspace |
| `Placement::from_optional(Option<&str>)` | `None` or blank gives `Shared`; anything else must be a name |
| `ParsePlacementError { input }` | the message lists the accepted values; `Classify` gives `Invalid` |
