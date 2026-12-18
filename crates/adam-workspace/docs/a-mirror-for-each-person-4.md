# A mirror for each person (4)

| | Unix | Windows |
|---|---|---|
| `login_shell` finds `bash` (else `sh`) as | a file with an execute bit on `PATH` | a file `bash.exe` on `PATH`, not the one in the system directory (the launcher of the Windows Subsystem for Linux) |
| `copy_into` copies a file's permission bits | all of them | the read-only attribute (the slot directory shows no write bit for a read-only file) |
| `copy_into` copies a symbolic link | as a link, when it stays inside the project | `WorkspaceError::Unsupported`, class `Unsupported`: the slot directory does not read a link |
| `add_base_checkout` links the slot's ignored files into the base | symbolic links | not at all: the base is whole as git sees it, without the installed dependencies |
| Reading a small file (`commondir`, `gitdir`) | `O_NOFOLLOW` and `O_NONBLOCK` | `FILE_FLAG_OPEN_REPARSE_POINT`, and a reparse point on the opened handle is refused |
| `testing_sandbox::GitSandboxServer` listens on | a socket file in the test's directory | a named pipe, and the server is the `adam-git-sandbox.exe` that the test builds |
| `testing_stdio`: the probe that finds a process by its marker | `/proc/<pid>/environ` | `Step::Unsupported`: Windows has no such file, and reading another process's memory needs `unsafe` |
