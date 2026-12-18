# PostgreSQL store: fault and race tests (ADR 0095)

Behind the feature `stronger`.

## Wire faults and kills (T3b)

Run with `cargo xtask ci stronger --only faults`.

- `tests/stronger_proxy_faults.rs`: a toxiproxy between store and database. A request cut, a reply cut, a reply cut
  at every offset of a commit, a stall.
- `tests/stronger_kills.rs`: the container killed after acknowledged commits; `pg_terminate_backend` of a backend
  waiting on a row lock; a statement cancelled by `statement_timeout`; a client killed mid-commit.

They skip without `ADAM_TEST_TOXIPROXY_URL` and `ADAM_TEST_POSTGRES_CONTAINER`, and fail under
`ADAM_TEST_REQUIRE_TOXIPROXY=1`.

Observed: after a backend is terminated, the pool may hand out its closed connection **once**
(`RecyclingMethod::Fast`). The first call fails with a retryable error, and the retry works.

## Memory model and races (T6)

`tests/stronger_memory.rs` (also enables `memory`) plays random `PgMemory` sequences against the reference model of
`Memory`. It starts 32 writers on two handles of four connections: audience limit, the last free slot between a new
lesson and a revival, a retried record, a record against a retire, concurrent retirements, two scopes.
`cargo xtask ci stronger --only postgres` runs it with the seed it prints.
