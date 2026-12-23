# adam-process-job

A Windows **Job Object** for one command and everything it starts. When the job closes or ends, Windows ends every
process in it.

On Unix [`adam-git-sandbox`](../adam-git-sandbox/README.md) runs git in its own process group and sends `SIGKILL` to
it, so a daemonised filter does not stay. Windows has no such group. A Job Object is the equal: the kernel keeps the
set and ends them all. This crate holds the one `unsafe` it needs, so `adam-git-sandbox` stays `forbid(unsafe_code)`.
It is apart from [`adam-owner-pipe`](../adam-owner-pipe/README.md): processes, not pipes, other Windows features,
another review.

| What | How |
|---|---|
| Everything dies with the job | `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. The server holds the only handle, so a killed server takes its commands with it |
| No breakaway | a child of a child is in the job too |
| No process runs before it is in the job | `Job::spawn` creates it suspended, assigns it, then resumes its thread |
| Limits | `Job::with_limits(&Limits)`: a memory limit for the whole job, a hard CPU rate cap, a user CPU time limit (past it, Windows ends the job at its next periodic check, some seconds later), an active-process limit and the below-normal priority class |
| What it used | `Job::accounting`: live processes, user CPU time, peak memory |
| End a command | `Job::terminate` ends every process now |
| No child holds the job | the handle is not inheritable, the job has no name |

The crate has no log line and writes nothing anywhere. Since Windows 8 a process in a job can join a second (nested
jobs); older systems are not supported.

```rust,ignore
let job = adam_process_job::Job::new()?; // or `Job::with_limits(&Limits::new().with_memory(1 << 30))`
let mut child = job.spawn(&mut command)?; // in a Tokio runtime
// ...
job.terminate()?; // or drop `job`
```

`Job` exists on Windows only; the crate is empty elsewhere. [Checks](docs/checks.md).
