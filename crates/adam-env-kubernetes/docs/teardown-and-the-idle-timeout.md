# Teardown, and the idle timeout

`kill(exec)` runs `adam-exec kill <id>` in the pod (the process, its descendants and its process group); it never fails, what
it cannot do is logged. Closing the exec client does not stop a command in the pod, so the caller kills the client **and**
calls this.

## Teardown, and the idle timeout

`release(run)` deletes the pod (with a two second grace period: the quota counts a pod until it is gone) and is idempotent: a
run with no pod is not an error. `held_runs()` lists the pods of this release by label
(`app.kubernetes.io/managed-by=adam-agent,app.kubernetes.io/instance=<release>`) and returns the run ids from the annotation,
which is what the coder's janitor sweeps at startup and every `WORKSPACE_SWEEP_SECS`.
