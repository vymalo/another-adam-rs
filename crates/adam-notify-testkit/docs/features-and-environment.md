# Features and environment

No Cargo features. `ADAM_TEST_REQUIRE_DB=1` turns a skipped suite into a failure.

## Tests

`tests/local.rs`: the suite against `LocalNotifier`, always on. The Postgres
adapter runs it from its own `tests/conformance.rs`. `tests/lossy.rs`: six cases of the lossy notifier
(above), always on, no server.

## See also

[`adam-runtime`](../../adam-runtime/README.md),
[`adam-notify-postgres`](../../adam-notify-postgres/README.md),
[`adam-store-testkit`](../../adam-store-testkit/README.md).
