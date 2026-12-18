# Tests: wire faults and kills (ADR 0095, T3b)

`tests/pooler.rs` runs the store, blob, body and activity conformance suites on a store whose pool reaches the server only through PgBouncer.
The pooler is 1.21 or later, in `pool_mode = transaction`, with `max_prepared_statements` above 0. `direct` is the server, and a statement timeout is set. The test also migrates twice.
It needs `ADAM_TEST_POSTGRES_URL` and `ADAM_TEST_POOLER_URL`, and fails instead of skipping under `ADAM_TEST_REQUIRE_DB=1`. `cargo xtask ci pooler` starts
the pooler and runs it; the `postgres-pooler` CI job calls that script. With `max_prepared_statements = 0` the suites fail, so the check does depend on the pooler's setting.

## Tests: wire faults and kills (ADR 0095, T3b)
