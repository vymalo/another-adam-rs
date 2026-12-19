# Confine: the OS limits on a command

Admission says whether a command may start. The OS holds it to what it was given. A command takes a seat, `Confine::confine` limits it before it starts, and `Confined::finish` says afterwards whether the OS stopped it (ADR 0065 decision 6). **A command stopped for a limit is not an error.** The result says `stopped: memory limit 2 GB` and the run goes on, so the model can change approach. adam itself is never stopped.

![A command takes a permit, is confined, runs, and finish reports whether the OS stopped it.](img/confine.svg)

| Backend | Enforces | `describe()` |
|---|---|---|
| `SystemdScope` | a transient scope per command: `MemoryMax`, `CPUQuota`, `TasksMax`, and the rlimits below except address space | `Full`, or `Partial` naming each controller not delegated |
| `Rlimits` | `RLIMIT_FSIZE`, `NOFILE`, `CPU`, `AS` (Linux), `nice` 10, a process group; never `NPROC` | `Partial`: no CPU share or process count; address space, not resident memory |
| `JobLimits` (Windows) | one Job Object per command: memory of the whole tree, a hard CPU rate cap, user CPU time, process count, kill on close, below-normal priority | `Partial(["file size"])` |
| `NoConfine` | nothing (the command runs elsewhere) | `None` |

`adam-coder` probes at start (`adam_confine::best_effort`) and logs what is enforced. The command must start through `Confined::spawn`, so the Job Object holds it before it runs. The macOS backend is not built. The Windows backend is *unverified* until `windows-test` has run it.
