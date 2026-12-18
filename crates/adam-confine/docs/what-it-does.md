# What it does

| Backend | Enforces | Needs |
|---|---|---|
| `Rlimits` | `RLIMIT_FSIZE`, `RLIMIT_NOFILE`, `RLIMIT_CPU`, `RLIMIT_AS` (Linux only), `nice` 10, idle I/O priority (Linux), a process group of its own | any Unix, no rights |
| `SystemdScope` | the same minus `RLIMIT_AS`, plus one transient scope per command with `MemoryMax`, `CPUQuota` and `TasksMax` | a systemd user manager that delegates `memory`, `cpu` and `pids` |
| `best_effort()` | `SystemdScope` when the memory controller is delegated, else `Rlimits` | probes once, at start |

`describe()` says what is enforced: `SystemdScope::detect` makes a real scope and **reads the limits back
from its cgroup**, so it reports `Partial` naming `memory`, `cpu share` or `process count` when a distribution does
not delegate that controller. `Rlimits` is always `Partial`: it caps no CPU rate and no process count (**never
`RLIMIT_NPROC`**, which on Linux counts every process of the user), and `RLIMIT_AS` caps the address space, not
resident memory, so a runtime that reserves much address space (a JVM, Node) needs a higher limit there.
