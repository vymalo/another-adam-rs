# Use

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
