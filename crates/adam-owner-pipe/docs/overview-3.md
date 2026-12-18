# Overview (3)

| What | How |
|---|---|
| Who may open the pipe | a protected DACL with one entry: all access to the SID of the user of the process token. No entry for the system, the administrators or `Everyone` |
| A pipe taken before this process | the first instance is made with `FILE_FLAG_FIRST_PIPE_INSTANCE`: when another process has the name, the call fails, and the server does not start (fail closed) |
| Clients on other machines | refused (`PIPE_REJECT_REMOTE_CLIENTS`) |
| Handles in child processes | not inherited (`bInheritHandle` is false), so a `git` that the server starts does not hold the pipe |
| The name | `\\.\pipe\` and one segment, checked by `validate_name` before any call |
| A server that is not ours | `open_client` opens the pipe at the identification level, finds the process behind it (`GetNamedPipeServerProcessId`), and compares the user of that process's token with the expected account (`ExpectedOwner`: the account of the client, or a SID). A server of another account, one that cannot be examined, or any failed step is `PermissionDenied` carrying `WrongServer`, and the caller has sent nothing |
