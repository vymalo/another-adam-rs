# adam-host

The contract between adam-rs and a host app: the process `Role`, the workspace `Placement`, and a small role-aware supervisor.

adam-rs is a **library** a host embeds. The host runs a **control plane** and **workers** over one durable store and picks each process's role. The enum lives here so every host shares it. The crate reads no environment variable: the host owns the name (`ROLE`) or flag.

## Role

`All` (default), `ControlPlane`, `Worker`: names `all`, `control-plane`, `worker`.

- `runs_control_plane()` and `runs_workers()` say what a role runs. `All` runs both.
- `Role::from_optional(Option<&str>)`: `None` or blank gives `All`. `FromStr` trims and ignores ASCII case; no aliases.
- `ParseRoleError` lists the accepted values and is `Invalid`.

`Role` is **closed**: a new role fails to compile in every host that matches on it, so none runs it by accident. A host that only calls the two methods is unaffected (ADR 0001).

## More

- [Placement](docs/placement.md): where a run's files live.
- [The supervisor](docs/supervisor.md): start, stop, health.
- [Usage](docs/usage.md): wiring a host.

## Features

| Feature | Default | Adds |
|---|---|---|
| `supervisor` | yes | `Host`, `Health`, `HostError`; `tokio`, `tokio-util`, `tracing` |
| `clap` | no | `ValueEnum` for `Role` and `Placement` |
| `serde` | no | serde as `"control-plane"`, `"a2a-only"` |

## Errors

Every `HostError` is `Internal`: exit and restart. The parse errors are `Invalid`.

Tests: `cargo test -p adam-host --all-features`.
