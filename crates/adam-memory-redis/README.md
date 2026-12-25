# adam-memory-redis

The L2 [`Memory`](../adam-memory/README.md) port on Redis: lessons that held across L1 scopes, shared across sessions. Redis here is **L2, a store, not an L1 cache** (ADR 0081 decision 2), so the adapter implements `Memory`, never `SiMemory`.

A lesson is keyed by audience and root cause within a `MemoryScope`. Two scopes on one Redis never see each other (decision 4). What a lesson may hold is `adam-memory`'s own rule, through `prepare`, shared with the in-process reference. Each call validates scope and audience before any key or connection. A retired lesson is kept, not served (decision 10).

`MEMORY_URL=redis://…` (or `rediss://…`) selects it in `adam-agent` and `adam-coder`, scoped by the agent's name, or by the verified person (`MemoryScopes`, over the same connection). `open` parses the URL. The first call connects.

```rust
let memory = RedisMemory::open("redis://127.0.0.1:6379", settings, MemoryScope::new("release-1"))?;
```

A `RedisError` is `MemoryError::Backend` (`Transient`, decision 12). A `WRONGTYPE` reply on an owned key is `Corrupt`.

## Keys

One hash per `(scope, audience)`: `<prefix>:<scope_len>:<scope>:<audience>`, prefix `adam-memory:v1` by default (`with_key_prefix` when Redis is shared). The field is the stored root cause. The value is the lesson as JSON.

`RedisEvidence` is the L2 `Evidence` port (ADR 0093, 0096) on the same server. It uses one hash per scope, `<prefix>:ev:<scope_len>:<scope>`. A field is a promotion id plus the L1 label. A tombstone is the field `!<promotion id>`.

- [Concurrency](docs/concurrency.md), [durability](docs/durability.md), [tests](docs/tests.md).
