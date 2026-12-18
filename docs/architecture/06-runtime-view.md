# Runtime view

How a task moves through adam-rs: request to events, the life of a run, and signals between processes.

| Page | Holds |
|---|---|
| [The path of a task](runtime/01-the-path-of-a-task.md) | request in, events out |
| [What the server guarantees](runtime/02-what-the-server-guarantees.md) | auth, errors, ownership, streams |
| [The run lifecycle](runtime/03-the-run-lifecycle.md) | states, leases, when a run is due |
| [Retries, cancel and deliver](runtime/04-retries-cancel-and-deliver.md) | what each does to a run |
| [A run as an A2A task](runtime/05-a-run-as-an-a2a-task.md) | state mapping, task ids |
| [Signals and events](runtime/06-signals-and-events.md) | `LISTEN`/`NOTIFY` between processes |
