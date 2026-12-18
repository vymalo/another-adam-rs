# The supervisor (3)

* **The first component to end on its own ends the host.** An error is `Stopped`, a panic is
  `Panicked` and an `Ok` before shutdown is `EndedEarly`. Each names the component.
* **Order.** The control plane stops first, so no new work comes in. The workers stop second, so
  the steps in flight can finish and commit.
* **Bounds.** `control_plane_drain(Some(d))` aborts the control plane after `d`. This is for
  connections that never close, such as SSE. `worker_grace(Some(g))` aborts the workers after
  `g`. `None`, the default, waits for ever. Set the grace below the orchestrator's kill
  timeout (Kubernetes `terminationGracePeriodSeconds`).
* **First failure wins.** A later failure is logged, not returned. A component that returns
  `Ok` after the host began to stop is not a failure.
* **Health.** `Health` is a shared handle. `ready()` is true when every started component is
  running and the host is not shutting down. `shutting_down()` is true from the first step of
  the stop. The host exposes it as it likes, for example `/readyz` returning 503.
