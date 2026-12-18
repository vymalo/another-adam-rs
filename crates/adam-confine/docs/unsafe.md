# `unsafe`

Three places, all here; every other crate keeps `forbid(unsafe_code)`. `src/child.rs`: setting a limit in the child needs
`Command::pre_exec`, a closure that makes system calls (`getrlimit`, `setrlimit`, `setpriority`, `ioprio_set`) and
nothing else. `src/helper.rs`: the raw system calls of Landlock, seccomp, `prctl` and `close_range` in the
`adam-sandbox-exec` program, which runs after `exec` in a process of its own (so it may allocate and lock freely).
`src/engine_check.rs`: the same helper's canary of the engine profile (below), raw calls for `sendmsg` with
`SCM_RIGHTS`, `mmap`, `ptrace`, `fork` and `unshare`, which it makes to see them refused.

## Not here

macOS (`DarwinBackground`, with a watchdog for memory) and Windows (`JobObject`) are a separate card; `Enforcement::Partial`
names what a backend leaves out, so they fit the port without changing it. The crate is `cfg(unix)`.
