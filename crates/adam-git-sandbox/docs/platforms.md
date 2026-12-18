# adam-git-sandbox: platforms

| | Unix | Windows |
|---|---|---|
| Transport (`transport::Transport`) | stream socket at `GIT_SANDBOX_LISTEN`, made in a `0700` directory, set `0600`, renamed into place | named pipe `\\.\pipe\name`, DACL for the process user only, from [`adam-owner-pipe`](../../adam-owner-pipe/README.md) |
| Command runs in | its own process group | a Job Object ([`adam-process-job`](../../adam-process-job/README.md)) |
| Ending it | `SIGKILL` to the group | `TerminateJobObject`, or the job closing when the server dies |
| Exit frame | code or signal | code only |
| Directory held as | descriptor; `openat` with `O_NOFOLLOW` | handle ([`adam-beneath-root`](../../adam-beneath-root/README.md)); `NtCreateFile` relative to it |
| Refuses | a symlink | every reparse point |

The Windows details are on [their page](windows.md).

## Tests

`transport::testkit::conformance` is the suite every transport passes. Unix runs it on every build. Windows runs it on a Windows runner only (CI job `windows-test`): its result is *unverified* until that job runs.

`cargo xtask check windows-check` fails when a file uses a Unix-only API.
