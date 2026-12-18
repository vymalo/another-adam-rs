# Exit codes

The service backend serves one agent, `Agents::name`: a task is a run of that agent. Several services
may share one database, each under its own name, because a run of another agent is refused
(`RuntimeTaskBackend`) and a worker claims only the agents it registered.

## Exit codes

`exit_code` walks the error chain from the outside in and returns the first code that fits, so a supervisor
can tell a deployment that is misconfigured (do not restart) from one whose database is down (restart later)
from a bug. The values are those of BSD `sysexits.h` (*unverified*, from memory; the header is not part of this
repository's sources).
