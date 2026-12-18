# Tests: the memory model and races (ADR 0095, T6)

The suite is the async [`memory_conformance!`](../../adam-memory-testkit/README.md) (`#[tokio::test]` cases), against a real Redis: two
configured scopes over one server for the decisive two-scope case. It is skipped when
`ADAM_TEST_REDIS_URL` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails); CI sets the flag.
Every test process writes under its own key prefix, so a run never reads a previous run's lessons.
`tests/redis.rs` adds the adapter's own three `#[tokio::test]` cases: a stored value that is not a lesson is
`Corrupt`, a dead port is a `Transient` backend failure, and an empty configured scope is refused
by `recall` and `retire` before any connection (that case needs no Redis and runs with no URL
configured).

## Tests: the memory model and races (ADR 0095, T6)

`tests/stronger_memory.rs` (feature `stronger`, needs `ADAM_TEST_REDIS_URL`; a missing one fails under `ADAM_TEST_REQUIRE_DB=1`) plays random sequences of
`RedisMemory` against the reference model of `Memory` and starts 32 writers on two adapters (the audience limit, the last free slot, a retried record, a record
against a retire, concurrent retirements, two scopes). `cargo xtask ci stronger --only redis` runs it.
