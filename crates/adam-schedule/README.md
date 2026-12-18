# adam-schedule

The schedules of an adam-rs agent folder (ADR 0060): when each is due, and the ids and conversations of the runs it
fires. `adam-agent-fs` reads and checks `schedules/<name>.md`. This crate evaluates them, with no clock or store
(every function takes the instants it needs), and runs them: the `adam.schedule` agent and `reconcile`.

![The scheduler run](scheduler.svg)

`adam-agent` and the coder run a folder's schedules with the worker component `reconcile_until_stopped`.
`adam-engine` calls `reconcile` once at `start`, before its worker. After a dev reload, a host reconciles with
`adam_assembly::LiveAssembly::schedules()`. The promotion pass is also a schedule (ADR 0096 slice P2).

## Pages

[Evaluation](docs/evaluation.md) · [Ids](docs/ids.md) · [The scheduler](docs/scheduler.md) ·
[A firing](docs/firing.md) · [`reconcile`](docs/reconcile.md) · [Caller schedules](docs/owned.md) ·
[Pause and resume](docs/pause.md) · [Ownership](docs/ownership.md)

Older sections: [last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md).
