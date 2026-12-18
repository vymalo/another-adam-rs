# adam-git-sandbox: Windows

- **Pipe.** It has the first-instance flag, so a process that took the name first makes the server fail to start. It refuses remote clients.
- **Server check.** The client opens the pipe at the identification level, reads the server's process id, and compares that process's token user with its own. Any failure writes nothing and fails with `ClientError::ForeignServer` (`Unauthenticated`, exit 77, never retried). Unix has no such check: its directory is `0700`.
- **Job.** The process starts suspended, joins the job, then resumes. No breakaway; the handle is not inheritable. A killed server leaves no command behind. A Unix group has no such guarantee.
- **Paths.** A directory is `bad_directory` if it is relative, drive-relative (`C:work`) or on a share. So is one with a component holding `..`, a separator, a wildcard or a colon. A device name (`NUL`, `CON`, `COM1`) or a trailing dot or space is refused too. The root matches as case-sensitive text, so another spelling fails closed.
- **`PATH`.** `FIXED_PATH` is the `usr\bin` of Git for Windows in its default place, plus system directories.
- **Stopping.** The server stops on Ctrl-C, Ctrl-Break, console close, logoff or shutdown.
- **Unsafe.** This crate stays `forbid(unsafe_code)`. The `unsafe` is in `adam-beneath-root`.
