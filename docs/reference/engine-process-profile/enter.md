# Entering the profile

```rust
use adam_confine::{EngineProfile, Sandbox};

// First thing in the engine process, before it makes a thread.
let profile = EngineProfile::new("/tmp/.tmpAb12/ipc").with_private_tmp("/tmp/engine-7f3a");
Sandbox::enter_current_process(&profile)?;
# Ok::<(), adam_workspace::ConfineError>(())
```

`enter_current_process` applies `no_new_privs`, a Landlock ruleset (files, TCP, abstract sockets, signals) and a seccomp
filter to the calling process. No spawn, work folder, namespaces or git guard.

- **Call it once, first thing, before the process makes a thread.** Landlock and seccomp bind the calling thread and later
  threads, not existing ones. It refuses a process with a second thread (it counts `/proc/self/task`) and a second call. A
  thread that has run may hold descriptors and mappings the profile would have denied, so synchronising threads is not
  used. Open descriptors stay usable: open nothing the engine should not keep.
- **Errors, always with nothing applied.** `ConfineError::Invalid`: the caller is at fault (a second thread or call, a path
  the profile refuses). `ConfineError::Unavailable`: the machine cannot (no Landlock or seccomp, an ABI below
  `with_min_landlock_abi`, a system call refused before any layer was on).
- **No half-confined process.** If seccomp fails after Landlock is on, the process aborts with a line on stderr; there is
  no degraded mode for a host to treat.
