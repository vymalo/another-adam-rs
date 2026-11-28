# 0092: the evidence and the checks

For people: [0092. The database pool is the host's setting, and a transaction-mode pooler is supported](../../../docs/decisions/0092-the-database-pool-is-the-hosts-setting-and-a-pooler-is-supported.md),
which states the decision. This page holds where each part is in the code and what proves it.

| Part | Where | Proof |
|---|---|---|
| The settings and their bounds | `crates/adam-postgres/src/pool.rs` (`PoolSettings::validate`) | its unit tests |
| The pool built from them | `crates/adam-postgres/src/config.rs` (`PgConfig::pool_with`; no start-up option) | `building_a_pool_adds_no_startup_option` |
| Minimum, idle timeout, lifetime | `pool.rs` (`maintain_once`, `spawn_maintenance`, weak pool) | interval test; not run against a server |
| The per-transaction timeout | `crates/adam-store-postgres/src/lib.rs` (`Conn`, `PgStore::conn`) | `the_statement_timeout_is_set_per_transaction_and_leaves_no_session_state` (needs `ADAM_TEST_POSTGRES_URL`) |
| The direct connection for the migration | `lib.rs` `migrate_with_floor` (`self.direct`) | by construction; no pooler in CI |
| Env and aliases | `crates/adam-service/src/database.rs` | its unit tests |
| Wiring, the listener on the direct URL | `crates/adam-service/src/serve.rs` `choose_store` | `serve` tests |
| The chart | `deploy/coder/templates/_helpers.tpl` (`coder.databasePoolEnv`), `_validate.tpl` | `tests/render-check.sh`, `tests/golden/database-pool.yaml` |

Invariants to check when this changes: no `std::env` in `adam-postgres` or `adam-store-postgres`; every store call goes
through `PgStore::conn`, never `self.pool.get()` outside `conn` and the migration (a bare one skips the timeout); nothing is `SET` on a session; the
default chart render is byte-identical to `tests/golden/combined.yaml`.
