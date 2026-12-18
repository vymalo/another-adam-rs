# adam-workspace: where a run's processes run

A run's files are a workspace. The processes that act on them (the project's checks, a command to look around, a
coding agent) run somewhere. `Environment` lets that be somewhere else without the callers changing. `Local` is the one
implementation here, and behaves as callers always saw. An implementation that runs processes elsewhere is a crate of
its own (ADR 0009 of the orchestration layer):
[`adam-env-kubernetes`](../../adam-env-kubernetes/README.md) makes a run pod of the run's own (ADR 0019).

A caller describes what to run (`ExecSpec`), asks the run's `EnvSession` to `prepare` it, and spawns what comes back
(`PreparedCommand`) in its own process group.

![An environment session](environment.svg)

**Paths are the same in every environment**: `cwd` is absolute and inside a slot of the run. Working directories, file
requests and git snapshots stay valid without mapping. All git work and the file tools stay in the caller whatever the
environment is, since they act on the shared files.

`ensure` may be slow (an image to build). It reports `EnvStep`s through `EnvProgress`, which the caller shows. It is
single-flight per run, and a caller may drop its future.
