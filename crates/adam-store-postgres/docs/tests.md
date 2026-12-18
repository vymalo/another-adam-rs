# PostgreSQL store: pooler test (ADR 0092)

`tests/pooler.rs` runs the store, blob, body and activity conformance suites with the pool reaching the server only
through PgBouncer 1.21 or later, in `pool_mode = transaction`, with `max_prepared_statements` above 0. `direct` is
the server, a statement timeout is set, and the test migrates twice. With `max_prepared_statements = 0` the suites
fail, so the check depends on that setting.

Needs `ADAM_TEST_POSTGRES_URL` and `ADAM_TEST_POOLER_URL`. Under `ADAM_TEST_REQUIRE_DB=1` it fails instead of
skipping. `cargo xtask ci pooler` starts the pooler and runs it (the `postgres-pooler` CI job).

[Fault and race tests](stronger.md).
