# API at a glance

**Built so far:** the promotion pass's schedule (ADR 0096 slice P2, [below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md#the-promotion-pass-as-a-scheduled-run)); slice 3, the evaluation; slice 4, the scheduler agent and `reconcile`; slice 5, `reconcile_store`,
and slice 6, `reconcile_until_stopped`, the worker component with which `adam-agent` and the coder run a folder's
schedules; `adam-engine` calls `reconcile` once at `start`, before its worker. After a dev reload, a host reconciles
with `adam_assembly::LiveAssembly::schedules()`.

## API at a glance
