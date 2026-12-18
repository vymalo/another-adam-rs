# adam-service: the process

`serve(config, Agents { name, card, register, options, inbound, child_sessions }, shutdown)`:

![The start, run and drain of serve](process.svg)

- The pool opens without connecting (`PgStore::connect_lazy`), then connects and migrates.
- A missing `child_sessions` helper is `ServeError::ChildSessions` (78). Otherwise the card lists the extension.

The service backend serves one agent, `Agents::name`: a task is a run of that agent. Several services may share one
database, each under its own name, because a run of another agent is refused (`RuntimeTaskBackend`) and a worker
claims only the agents it registered.
