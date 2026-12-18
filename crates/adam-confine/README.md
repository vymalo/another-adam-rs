# adam-confine

The Unix backends of the `Confine` port of `adam-workspace`: OS limits on a command (ADR 0065, decision 6).
A command is stopped for its own overuse, and **adam is not**. `cfg(unix)`.
macOS and Windows are a separate card.

| Backend | Enforces | Needs |
|---|---|---|
| `Rlimits` | `RLIMIT_FSIZE`, `NOFILE`, `CPU`, `AS` (Linux), `nice` 10, idle I/O priority, own process group | any Unix |
| `SystemdScope` | the same minus `AS`, plus a transient scope with `MemoryMax`, `CPUQuota`, `TasksMax` | a systemd user manager delegating `memory`, `cpu`, `pids` |
| `best_effort()` | `SystemdScope` if memory is delegated, else `Rlimits` | probes once |
| [`Sandbox`](docs/sandbox.md) | the above plus read, write, network, signal limits | bwrap, a helper |

`describe()` says what is enforced: `SystemdScope` **reads the limits back from the cgroup**. `Rlimits` is always
`Partial`: no CPU rate, no process count (**never `RLIMIT_NPROC`**: it counts all the user's processes), and
`RLIMIT_AS` caps address space, so a JVM needs more.

```rust
let confine = adam_confine::best_effort();
let mut cmd = tokio::process::Command::new("make");
let confined = confine.confine(&mut cmd, &ProcessLimits::new().with_memory(2 << 30))?;
// spawn, wait; `confined.finish(Ended::from(status)).await` says if the OS stopped it
```

The kernel kills a command over its memory (`Stopped::Memory`); a file over `RLIMIT_FSIZE` is
`Stopped::FileSize`. Neither is an error: the tool tells the model. `stop()` kills the whole scope.

[`unsafe` and tests](docs/unsafe-and-tests.md).
