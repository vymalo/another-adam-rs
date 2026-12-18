# The engine-process profile

`adam-confine` confines a **running process** for a host application's embedded browser engine: the host starts it, and it
confines itself first thing. The command sandbox of the local agent wraps a program the host starts; this does not.

- [Entering the profile](engine-process-profile/enter.md)
- [Allowed](engine-process-profile/allowed.md), [read grants](engine-process-profile/grants.md) and
  [descriptors](engine-process-profile/descriptors.md)
- [Denied](engine-process-profile/denied.md)
- [Where it differs from the first spec](engine-process-profile/differs.md)
- [The probe](engine-process-profile/probe.md)
- [Limits the host knows about](engine-process-profile/limits.md) and [tests](engine-process-profile/tests.md)
