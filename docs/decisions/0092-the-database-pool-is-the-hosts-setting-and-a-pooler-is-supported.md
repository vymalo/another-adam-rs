# 0092. The database pool is the host's setting, and a transaction-mode pooler is supported

Status: **Accepted** (2026-11-28). The owner said on 2026-11-28: *"we need external control over the db-pool for
better scaling. All backends should know how to configure that"*. The contract (names, defaults, bounds) is the
owner's, shared by every backend; this ADR is how adam-rs meets it.

## Context

The pool was sized by `ADAM_PG_POOL_SIZE` and bounded by `ADAM_PG_STATEMENT_TIMEOUT_MS`, both read with
`std::env` inside `adam-store-postgres`. The timeout was a start-up option (`-c statement_timeout`), which PgBouncer
drops. The migration held a session advisory lock on a connection of the pool, the notification listener opened its
own connection on the same URL, and the chart had no values for any of it. So the service could not run behind a
transaction-mode pooler, and a deployment could not size its pool without `config.extraEnv`.

## Decisions

1. **The host reads, the library receives.** `adam-service` reads the settings (`ADAM_DATABASE_*`, table in
   `crates/adam-service/src/database.rs`) and hands them to `PgStore::from_settings(config, direct, &PoolSettings)`.
   `adam-store-postgres` and `adam-postgres` read no environment variable. `PgStore::connect` is the default pool
   (16, no timeout); a library user who relied on `ADAM_PG_POOL_SIZE` through `connect` now passes the size.
2. **Every knob is deadpool's or enforced beside it.** Maximum and acquire timeout are deadpool's. The minimum, the
   idle timeout and the lifetime are enforced by one task (`adam_postgres::spawn_maintenance`) that holds the pool
   weakly and calls `Pool::retain` and tops the pool up to the minimum; it runs only when one of the three is set.
3. **The statement timeout is `SET LOCAL` in a transaction.** The store's connection handle runs a statement that
   would be a single autocommit statement inside `BEGIN; SET LOCAL statement_timeout = N; ...; COMMIT` when the
   timeout is set, and sets it at the start of the transactions the store opens itself. With the timeout `0` nothing
   changes: no extra round trip. When set, an autocommit statement costs `BEGIN` + `SET LOCAL` + the statement +
   `COMMIT` (one more round trip than before for the pair, three more in all). The start-up option and
   `PgConfig::with_statement_timeout_ms` are gone.
4. **`ADAM_DATABASE_DIRECT_URL`** names the database itself. The migration (a session advisory lock on a connection
   it takes out of the pool) and the notification listener's `LISTEN` use it; without it they use `DATABASE_URL`.
   It must differ from `DATABASE_URL`. Everything else (`pg_advisory_xact_lock`, `pg_notify`, prepared statements
   through `prepare_cached`) is safe through a transaction-mode pooler.
5. **`prepare_cached` needs the pooler to track prepared statements.** The driver prepares at protocol level and
   reuses the statement on a later transaction, which may be another server connection. PgBouncer tracks
   protocol-level named prepared statements in transaction mode when `max_prepared_statements` is above 0 (1.21 or
   later). A pooler that does not (PgBouncer before 1.21, or the setting at 0) fails with *prepared statement does
   not exist*; run such a deployment on `DATABASE_URL` alone, without a pooler.
6. **The old names stay as deprecated aliases.** `ADAM_PG_POOL_SIZE` is `ADAM_DATABASE_POOL_MAX_CONNECTIONS` and
   `ADAM_PG_STATEMENT_TIMEOUT_MS` is `ADAM_DATABASE_STATEMENT_TIMEOUT_MS`: read when the new name is unset, with a
   warning at startup; both set to different values is exit 78.
7. **No configuration file.** `adam-service` is configured by environment variables only, so there is no YAML form
   of the keys here; the chart's `database.*` values are that form.
8. **The chart** writes each variable only when its value is set (null by default), so every existing render and
   golden is unchanged. `database.directUrlSecret` names the Secret of the direct URL.

## Consequences

* A bad value is exit 78 naming the variable, never a URL. The chart refuses the same bounds at render.
* `deploy/coder` is read by another repository (the platform's parity goldens): the new values default to nothing, so
  its goldens do not move; a deployment that sets them gets env it must render the same way.
* `PgStore::from_config(config, n)` and `connect*` keep their signatures. `pool_size_from_env`,
  `statement_timeout_ms_from_env` and `PgConfig::with_statement_timeout_ms` are removed.
* `adam-agent export` and `adam-coder export` open the store with the defaults (`open_store`); `open_store_with`
  takes the settings.

## Facts

* PgBouncer, `max_prepared_statements`: "PgBouncer tracks protocol-level named prepared statements related commands
  sent by the client" in transaction and statement pooling mode; default 200 in the current page. *Verified
  2026-11-28*, https://www.pgbouncer.org/config.html. The page names no version: "1.21 or later" is the contract's
  claim, *unverified* here.
* PgBouncer, `server_reset_query`: in transaction pooling "clients must not use any session-based features". *Verified
  2026-11-28*, same page.
* The pooler test is not run against PgBouncer in CI (no PgBouncer in the compose stack): the store's tests prove the
  `SET LOCAL` and the direct connection against PostgreSQL, not a pooler. *Unverified* end to end.

The evidence: [0092: the evidence and the checks](../../.agents/docs/decisions/0092-the-database-pool-is-the-hosts-setting-and-a-pooler-is-supported.md).
