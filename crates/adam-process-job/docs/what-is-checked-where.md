# What is checked where

| Check | Runs on |
|---|---|
| The crate type-checks for Windows | CI, `cargo xtask check windows-check` |
| A command runs in the job; the job handle is not inheritable; a child and its grandchild are in the job; a timeout that ends the job kills both; dropping the job kills both | a Windows runner only (tests in `src/windows.rs`, CI job `windows-test`). *Unverified*: not run yet |

Facts about Windows here come from the Microsoft documentation of Job Objects, `CreateProcess` and `AssignProcessToJobObject`
(*verified* by reading, 2026-12-13; not by a run). Since Windows 8 a process that is already in a job can be put in a second one (nested jobs). This crate does not support older
systems.

## Tests

```sh
cargo check -p adam-process-job --target x86_64-pc-windows-gnu --tests --locked
cargo test -p adam-process-job --locked   # on Windows
```
