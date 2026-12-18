# Embed: a restart that claims its runs at once

Part of [what the host gives](what-the-host-gives.md).

This is opt-in. By default (`Limits::worker_id: None`) every start has a random worker id and releases nothing. A restarted application therefore waits up to `lease_ttl` for the runs it was stepping, on a store that keeps leases.

SQLite keeps no leases: its lock allows one process per file, and `start` clears every lease the file holds. Run one
engine per SQLite file, or a second would take the first one's runs.

Set `Some(id)` only for a store no other engine shares (a store per install). The host promises that no other live
engine uses that id, and `start` releases the leases the id holds. In one process, `start` refuses a second live
engine with the same id on the same store (`WorkerIdInUse`). It cannot see other processes: a broken promise steps a
run twice. To restart in the same process, call `shutdown` first.
