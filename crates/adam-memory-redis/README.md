# adam-memory-redis

The L2 [`Memory`](../adam-memory/README.md) port on Redis: the lessons that held across L1 scopes,
shared across sessions. Redis here is **L2, a store and not an L1 cache** (ADR 0081 decision 2):
a database reached over the network is L2 even when one agent alone uses it, so this adapter
implements `Memory` and never `SiMemory`. Within the adapter's configured `MemoryScope`, a lesson is
keyed by its audience and its root cause, and two scopes on one Redis never see each other's
lessons (decision 4).

## Parts

- [Keys](docs/keys.md)
- [Evidence](docs/evidence.md)
- [Concurrency](docs/concurrency.md), [more](docs/concurrency-2.md), [more](docs/concurrency-3.md)
- [Usage, Durability](docs/usage.md)
- [Tests](docs/tests.md)
- [Tests: the memory model and races (ADR 0095, T6)](docs/tests-the-memory-model-and-races-adr-009.md)
- [A new required method](docs/a-new-required-method.md)
