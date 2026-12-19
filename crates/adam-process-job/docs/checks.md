# adam-process-job: what is checked where

```sh
cargo check -p adam-process-job --target x86_64-pc-windows-gnu --tests --locked
cargo test -p adam-process-job --locked   # on Windows
```

| Check | Runs on |
|---|---|
| the crate type-checks for Windows | CI, `cargo xtask check windows-check` |
| each limit of `Limits`: one that Windows refuses is `InvalidInput`; a job past its user time is ended; a job at its process limit does not run another process | a Windows runner only (`src/windows.rs`, CI job `windows-test`). *Unverified*: not run yet |
| a command runs in the job; the handle is not inheritable; a child and grandchild are in the job; a timeout that ends the job kills both; dropping the job kills both | a Windows runner only (`src/windows.rs`, CI job `windows-test`). *Unverified*: not run yet |

Facts about Windows come from the Microsoft documentation of Job Objects, `CreateProcess` and
`AssignProcessToJobObject` (*verified* by reading, 2026-12-13, not by a run).
