# Holding a command and what it starts

A command never outlives its connection, so the server must be able to end git and everything git started. That is one module,
`containment`, with one implementation per target.

| Target | The command runs in | Ending it | The exit frame says |
|---|---|---|---|
| Unix | a process group of its own | `SIGKILL` to the group | the code, or the signal |
| Windows | a Job Object, made by [`adam-process-job`](../../adam-process-job/README.md) | `TerminateJobObject`; or closing the job, which Windows does when the server dies | the code. There is no signal: `signal` is empty |

On Windows the process is made suspended, put in the job, and only then resumed, so nothing it starts is outside the job. The
job allows no breakaway and its handle is not inheritable. Closing the job ends every process in it, so a server that is killed
leaves no command behind. A Unix group has no equal of that last guarantee.
