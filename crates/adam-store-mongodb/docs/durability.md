# Durability

Every write is acknowledged from the journal. The store gives its collections the write concern of the `Database`
handle (a connection string's `w=`, `wtimeoutMS=`, `journal=`) **with `j: true` added**. The contract of `Store` is
that an acknowledged write survives a crash. A standalone `mongod` on its default (`w: 1`, no `j`) acknowledges
before the journal is flushed, so a `SIGKILL` lost an acknowledged commit (`acknowledged_writes_survive_a_server_kill`
lost one in 5 of 8 runs on MongoDB 8.0).

| Deployment | What an acknowledged write survives |
|---|---|
| standalone, any URI | a crash or `SIGKILL` of the server: the write is in the journal |
| replica set, URI with `w=majority` (or the server's default) | the above, and the loss of a minority of members |
| replica set, `w=1` in the URI | a crash of the primary only if it recovers; use `w=majority` for failover |
