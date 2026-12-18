# adam-memory-redis: tests

```sh
ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379 cargo test -p adam-memory-redis
```

The suites skip when `ADAM_TEST_REDIS_URL` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then they fail; CI sets it). Each test process writes under its own key prefix, so a run never reads an earlier run's lessons.

- `tests/conformance.rs`: the async [`memory_conformance!`](../../adam-memory-testkit/README.md) against a real Redis, with two scopes on one server for the decisive case.
- `tests/evidence_conformance.rs`: `evidence_conformance!`.
- `tests/redis.rs`: the adapter's own cases. A stored value that is not a lesson is `Corrupt`. A dead port is `Transient`. An empty scope is refused by `recall` and `retire` before any connection (no Redis needed). A flushed script cache is loaded again. The scripts keep the stored lesson whole.
- `tests/stronger_memory.rs` (feature `stronger`): random sequences against the reference model, and 32 writers on two adapters. Run `cargo xtask ci stronger --only redis`.
- `tests/baseline.rs` (`#[ignore]`, ADR 0094 B1): round trips, server commands, latency and bytes per operation. Run it on a server nothing else uses: `ADAM_TEST_REDIS_URL=… cargo test -p adam-memory-redis --test baseline -- --ignored --nocapture`.
