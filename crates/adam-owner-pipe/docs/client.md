# adam-owner-pipe: client and directory

`open_client` opens the pipe at the identification level, finds the process behind it (`GetNamedPipeServerProcessId`),
and compares the user of that process's token with the expected account (`ExpectedOwner`: the client's account, or a
SID).

A server of another account, one that cannot be examined, or any failed step is `PermissionDenied` carrying
`WrongServer`. The caller has sent nothing.

`make_directory_private` sets a protected DACL with one entry (all access for the user, inherited by what is made in
it) on a directory handle. The slot directory of `adam-workspace` uses it.
