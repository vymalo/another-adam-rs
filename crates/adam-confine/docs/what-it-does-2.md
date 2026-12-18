# What it does (2)

```rust
use adam_confine::best_effort;
use adam_workspace::{Confine, ProcessLimits};

let confine = best_effort();
let mut cmd = tokio::process::Command::new("sh");
cmd.arg("-c").arg("make");
let confined = confine.confine(&mut cmd, &ProcessLimits::new().with_memory(2 << 30))?;
// set stdio, spawn, wait ...
// `confined.finish(Ended::from(status)).await` says `Some(Stopped::Memory { .. })` when the OS stopped it.
# Ok::<(), adam_workspace::ConfineError>(())
```

* A command that passes its memory is killed by the kernel; the scope's `Result` is `oom-kill` and `finish` returns
  `Stopped::Memory`. A file over `RLIMIT_FSIZE` is `Stopped::FileSize` (the signal, or a shell's `128 + signal`).
  Neither is an error: the tool tells the model and the run goes on.
* `stop()` kills the whole scope, which a process that left its process group cannot escape. `finish()` resets the
  scope, so none piles up in the user manager.
* The scope's unit is `adam-cmd-<pid>-<n>` under the slice `adam-commands`.
