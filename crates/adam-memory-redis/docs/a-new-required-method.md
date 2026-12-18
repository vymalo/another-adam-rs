# A new required method

`Memory` is a port: a new required method breaks every implementer. Say so in the pull request and
here (CLAUDE.md rule 2). The suite in `adam-memory-testkit` is what proves an implementation.

ADR 0093 slice S1 made `Memory` async: `RedisMemory` now awaits the client, and the workspace's `redis`
dependency gained `tokio-rustls-comp`.
