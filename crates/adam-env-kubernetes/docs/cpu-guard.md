# CPU guard (draft)

Detects a mining run pod. Off unless `Settings::cpu_guard` is `Some(GuardSettings { thresholds, action })`
(the coder's `RUN_POD_CPU_GUARD*`). With it off no request is made.

- `CpuSource::usage(pod)` reads what a pod used from **outside** it. `MetricsApiSource` reads
  `metrics.k8s.io/v1beta1` `PodMetrics` (needs metrics-server): `404` or a missing container is `Ok(None)`, any
  other failure `CpuError::Unavailable` (transient). `CpuBudget::of(&Pod, container)` is the container's CPU limit,
  else its request.
- `guard::PodWindow::judge(Observation, &Thresholds, now)` is the pure rule. **R1** flags a pod at or above
  `high_fraction` CPU with no tool activity for `quiet`, held for `sustained` with no gap in samples. **R2** (off
  unless `warn` is set) only warns. Warm-up samples are ignored; unreadable metrics are `Unknown`, never a flag.
- `KubeEnvironment::guard_sweep()` looks at every ready pod of this worker (`guard_loop()`, `spawn_guard()` repeat
  it every `sample`). Only a high-CPU pod is asked `adam-exec active-fg`; an unreadable pod counts as busy; a
  `bg-` command alone is activity only inside `quiet`.
- On R1: `Stop` with a `RunStopper` **cancels the run first** (`stop(run, "cpu_guard")`, the coder's
  `Runtime::cancel`), then deletes the pod. `ensure` is then `EnvError::Refused` and `seal` makes nothing until
  `release`. A failure is retried next sweep.
- Logs carry the 12-hex run hash, never run id, command, path or secret. Counters
  `adam.run_pod.cpu_guard.{flags,samples,stops}` ([`adam-otel`](../../adam-otel/README.md)).
- The idle sweep (`reap_idle`) spares a pod while the guard's last reading of it (no older than `2 x sample`) is at or above
  `high_fraction` and the guard has not flagged it (R1) or stopped it. Without that, a quiet pod would be reaped (default 300 s)
  before R1 can fire (quiet + sustained). Unreadable metrics, or a guard that is off, spare nothing: the sweep frees the pod as before.
