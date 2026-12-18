# Tests: the memory model and races (ADR 0095, T6)

`tests/stronger_proxy_faults.rs` (a toxiproxy between the store and the database: a request cut, a reply cut, a reply cut at every offset of a commit, a stall) and
`tests/stronger_kills.rs` (the database container killed after acknowledged commits, `pg_terminate_backend` of a backend that waits on a row lock, a statement
cancelled by `statement_timeout`, a client process killed mid-commit), both behind the feature `stronger`. They skip without `ADAM_TEST_TOXIPROXY_URL` and
`ADAM_TEST_POSTGRES_CONTAINER` (and fail under `ADAM_TEST_REQUIRE_TOXIPROXY=1`); `cargo xtask ci stronger --only faults` runs them. Observed: after a backend is
terminated the pool may hand out its closed connection **once**, so the first call fails with a retryable error and the retry works (`RecyclingMethod::Fast`).

## Tests: the memory model and races (ADR 0095, T6)
