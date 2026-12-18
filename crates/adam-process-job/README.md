# adam-process-job

A Windows **Job Object** for one command and everything it starts. When the job is closed or ended, Windows ends every
process in it.

On Unix [`adam-git-sandbox`](../adam-git-sandbox/README.md) runs git in a process group of its own. It sends `SIGKILL` to the
group, so a filter that daemonised does not stay. Windows has no such group to kill. A Job Object is the equal: the kernel
keeps the set of processes and ends them all. This crate holds the one place that needs `unsafe` for it, so `adam-git-sandbox`
stays `forbid(unsafe_code)`.

It is a crate of its own, not a module of [`adam-owner-pipe`](../adam-owner-pipe/README.md). It is another subject (processes,
not pipes) with other Windows features and another review. A reader of one needs none of the other.

| What | How |
|---|---|
| Everything dies with the job | `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: when the last handle of the job is closed, Windows ends every process in it. The server holds the only handle, so a server that is killed takes its commands with it |
| No process leaves the job | the job allows no breakaway, so a process cannot start one outside it. A child of a child is in the job as well |
| No process runs before it is in the job | `Job::spawn` creates the process suspended, puts it in the job, and only then resumes its thread |
| The end of a command | `Job::terminate` ends every process in the job now |
| No child holds the job | the handle is not inheritable, the job has no name, and no other process can open it |

The crate has no log line and writes nothing anywhere.

## Use

```rust,ignore
let job = adam_process_job::Job::new()?;
let mut child = job.spawn(&mut command)?; // in a Tokio runtime
// ...
job.terminate()?; // or drop `job`
```

`Job` exists on Windows only. The crate is empty on other targets.

## What is checked where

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
