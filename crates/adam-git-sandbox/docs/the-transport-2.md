# The transport (2)

The client checks the server before it sends a byte. It opens the pipe at the identification impersonation level, so the
server can learn who the client is and cannot act as it. It then reads the process id behind the pipe, opens that process, and
compares the user of its token with the user of the client. The check fails closed. Another user, a process the client cannot open, or any failed step
writes nothing. The call fails with `ClientError::ForeignServer` (class
`Unauthenticated`, exit code 77, never retried). The Unix socket has no such check: its directory is `0700`.

`transport::testkit::conformance` is the suite every transport passes. With no server there is no stream. Bytes go both ways, and
each side sees the other's end of file. Clients at once get streams of their own. A taken address is not bound twice, `close` gives
the address up, and a dead server's address is taken over. The Unix transport runs the suite on every build. The Windows one runs
it on a Windows runner only: its behaviour is *unverified* until then.
