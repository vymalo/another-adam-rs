# adam-memory-redis: durability

Redis is a cache until its deployment says otherwise. A lesson store needs two settings the adapter **documents and cannot enforce**:

- `appendonly yes` with `appendfsync everysec` (or `always`, for a smaller window at a latency cost). Without AOF a restart can lose lessons since the last snapshot.
- `maxmemory-policy noeviction`. An eviction policy would **silently drop lessons**, breaking decision 10 ("kept, not deleted") without an error. Bounds refuse a full audience, so the server should refuse a full memory the same way.

The local stack's `redis` service (`compose.yaml`) ships exactly these. `rediss://` works through the bundled webpki roots (`tls-rustls-webpki-roots`).

## A new required method

`Memory` is a port: a new required method breaks every implementer. Say so in the pull request and here (CLAUDE.md rule 2). The suite in `adam-memory-testkit` proves an implementation.
