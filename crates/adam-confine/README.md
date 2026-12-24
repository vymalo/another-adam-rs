# adam-confine

The backends of the `Confine` port of `adam-workspace`: OS limits on a command (ADR 0065, decision 6).
A command is stopped for its own overuse, and **adam is not**. The Unix backends are `cfg(unix)`, `JobLimits` is
`cfg(windows)`, and `DarwinBackground` is `cfg(target_os = "macos")`.

| Backend | Enforces | Needs |
|---|---|---|
| `Rlimits` | `RLIMIT_FSIZE`, `NOFILE`, `CPU`, `AS` (Linux), `nice` 10, idle I/O priority, own process group | any Unix |
| `SystemdScope` | the same minus `AS`, plus a transient scope with `MemoryMax`, `CPUQuota`, `TasksMax` | a systemd user manager delegating `memory`, `cpu`, `pids` |
| `DarwinBackground` (macOS) | the same as `Rlimits` minus `AS`, plus background priority and a watchdog that reads the command's memory once a second | the command starts through `Confined::spawn` |
| `JobLimits` (Windows) | one Job Object per command: memory of the whole tree, a hard CPU rate cap, user CPU time, process count, kill on close, below-normal priority. **Not** file size | Windows 10; the command starts through `Confined::spawn` |
| `best_effort()` | `SystemdScope` if memory is delegated, else `Rlimits`; on Windows `JobLimits`, on macOS `DarwinBackground` | probes once (Unix) |
| [`Sandbox`](docs/sandbox.md) | the above plus read, write, network, signal limits | Linux: bwrap, a helper. [macOS](docs/sandbox-macos.md): nothing to install |

`describe()` says what is enforced: `SystemdScope` **reads the limits back from the cgroup**. `Rlimits` is always
`Partial`: no CPU rate, no process count (**never `RLIMIT_NPROC`**: it counts all the user's processes), and
`RLIMIT_AS` caps address space, so a JVM needs more.

```rust
let confine = adam_confine::best_effort();
let mut cmd = tokio::process::Command::new("make");
let confined = confine.confine(&mut cmd, &ProcessLimits::new().with_memory(2 << 30))?;
// spawn, wait; `confined.finish(Ended::from(status)).await` says if the OS stopped it
```

On Windows `describe()` is `Partial(["file size"])`, and `finish` reads the job's accounting: `Stopped::Cpu` when the
job used its CPU time, `Stopped::Memory` when a command that failed had committed 95 % of its limit, else `None`. The
process starts suspended and is put in the job by `Confined::spawn`; one started with `Command::spawn` runs unlimited.

The kernel kills a command over its memory (`Stopped::Memory`); a file over `RLIMIT_FSIZE` is
`Stopped::FileSize`. Neither is an error: the tool tells the model. `stop()` kills the whole scope.

[`unsafe` and tests](docs/unsafe-and-tests.md).
