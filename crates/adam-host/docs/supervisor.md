# adam-host: the supervisor

A component is an async closure `FnOnce(CancellationToken) -> impl Future<Output = Result<(), BoxError>> + Send + 'static`. The host registers **all** its components. `run` starts only those that match the role: `.control_plane(name, f)` when `runs_control_plane()`, `.worker(name, f)` when `runs_workers()`. With none, `run` returns `HostError::NothingToRun`.

![start and stop order](shutdown.svg)

- **The first component to end on its own ends the host.** An error is `Stopped`, a panic `Panicked`, an `Ok` before shutdown `EndedEarly`. Each names the component.
- **Order.** The control plane stops first, so no new work comes in. Workers stop second, so steps in flight commit.
- **Bounds.** `control_plane_drain(Some(d))` aborts the control plane after `d` (for SSE connections that never close). `worker_grace(Some(g))` aborts workers after `g`. `None`, the default, waits for ever. Keep the grace below the orchestrator's kill timeout (`terminationGracePeriodSeconds`).
- **First failure wins.** Later failures are logged. An `Ok` after the stop began is not a failure.
- **Health.** `host.health()` gives a shared handle. `ready()` is true while every component runs and the host is not stopping. `shutting_down()` is true from the first step of the stop. Expose it as you like, for example `/readyz` returning 503.
