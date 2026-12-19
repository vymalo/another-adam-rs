# Teardown and idle timeout

`release(run)` deletes the pod (2 s grace, as the quota counts it until it is gone) and is idempotent.
`held_runs()` lists this release's pods by label and returns run ids from the annotation, which the coder's
janitor sweeps at startup and every `WORKSPACE_SWEEP_SECS`.

`reap_idle` deletes a pod no command used for `Settings::idle` (900 s default; `None` never sweeps); the next
`ensure` makes another, as the files are on the volume. The clock is this process's: `ensure`, `prepare` and
`kill` restart it. Only pods annotated with this worker are swept, and a pod is asked `adam-exec active` first, so a
long build or dev server keeps it; an unaskable pod waits for the next sweep. With the CPU guard on, a pod it last read at or above `highFraction` (read within two sample periods) is spared too, until the guard flags or stops it; unreadable metrics spare nothing. `EnvSession::instance` is the pod
UID; the coder reads it to learn the pod was remade and reruns the lifecycle commands (ADR 0052).
