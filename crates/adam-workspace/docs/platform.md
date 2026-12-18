# adam-workspace: the rest of the platform differences (slice 7)

The crate compiles on Windows and its tests run there (CI job `windows-test`, `xtask ci windows-test`).
`xtask check windows-check` fails on a Unix-only API in any file.

| | Unix | Windows |
|---|---|---|
| `login_shell` finds `bash` (else `sh`) as | a file with an execute bit on `PATH` | a file `bash.exe` on `PATH`, not the one in the system directory (the WSL launcher) |
| `copy_into` copies permission bits | all | the read-only attribute |
| `copy_into` copies a symbolic link | as a link, when it stays inside the project | `WorkspaceError::Unsupported`, class `Unsupported` |
| `add_base_checkout` links the slot's ignored files into the base | symbolic links | not at all: the base is whole as git sees it, without installed dependencies |
| Reading a small file (`commondir`, `gitdir`) | `O_NOFOLLOW` and `O_NONBLOCK` | `FILE_FLAG_OPEN_REPARSE_POINT`; a reparse point on the opened handle is refused |
| `testing_sandbox::GitSandboxServer` listens on | a socket file in the test's directory | a named pipe; the server is the `adam-git-sandbox.exe` the test builds |
| `testing_stdio` finds a process by its marker | `/proc/<pid>/environ` | `Step::Unsupported`: no such file, and reading another process's memory needs `unsafe` |

A Unix-only test says why: it reads `/proc`, plants a named pipe, copies a link to `/etc/passwd`, or checks the
execute bit.
