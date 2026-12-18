# The transport

How a client reaches the server is one trait, `transport::Transport`, and the server and the client touch nothing else. A
connection carries one command; what it is made of is the transport's business.

| Target | Transport | The address | Only the user can reach it because |
|---|---|---|---|
| Unix | a stream socket | a path, `GIT_SANDBOX_LISTEN` | the socket is made in a `0700` directory, set to `0600`, then renamed into place |
| Windows | a named pipe | `\\.\pipe\name` | the pipe has a DACL with one entry, for the user of the process, made by [`adam-owner-pipe`](../../adam-owner-pipe/README.md) |

The Windows pipe has the first-instance flag. A process that took the name first makes the server fail to start, so it never
receives the clients. The pipe refuses clients on other machines.
