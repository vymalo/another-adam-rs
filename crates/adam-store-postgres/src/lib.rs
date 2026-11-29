//! PostgreSQL implementation of [`adam_core::Store`].
//!
//! # Schema
//!
//! Six tables (names prefixed, `adam_` by default):
//!
//! * `adam_runs`: one row per run. `state` is `JSONB`, so runs are queryable
//!   from SQL for dashboards and debugging. `sched_at` is the precomputed "due
//!   at" time; claiming is a range scan on a partial index over it. `owner`
//!   (schema version 2) is the worker a pinned claim tied the run to; it is
//!   never cleared, and `NULL` for a run no pinned claim has taken.
//! * `adam_journal`: one row per recorded step, primary key `(run_id, seq)`,
//!   deleted with its run through `ON DELETE CASCADE`.
//! * `adam_push` (schema version 3): one row per A2A push-notification configuration, primary
//!   key `(run_id, id)`, deleted with its run through `ON DELETE CASCADE`. `config` holds the
//!   webhook **with its credentials, as the client gave them**; `cursor` is how far delivery
//!   got. A partial index over `(agent, next_attempt_at)` for active configs is the claim scan.
//! * `adam_blob` and `adam_run_blob` (schema version 5, part 1): file bytes out of the run.
//!   `adam_blob` is content-addressed (`digest` is the primary key, `size` is checked against the
//!   bytes) and shared by every run that names a digest; `adam_run_blob` is the append-only set of
//!   digests one run references, primary key `(run_id, digest)`, deleted with its run.
//! * `adam_memory_lesson` (schema version 10, [ADR 0081](../../docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)'s
//!   L2): the lessons of an L2 memory, keyed `(scope, audience, root_cause)`. It is created by
//!   **every** migration, whatever the `memory` feature says, so a binary that stamps version 10
//!   never leaves a feature-enabled one on a schema with no table. Written and read by `PgMemory`
//!   (feature `memory`).
//!
//! # Concurrency
//!
//! * Commits are a single `UPDATE .. WHERE version = $expected`; one that carries blob references
//!   writes them in the same transaction, so a commit that loses the version check writes none.
//! * Claiming uses `FOR UPDATE SKIP LOCKED`, so concurrent workers split the due
//!   runs between them instead of queueing on the same rows. A pinned claim adds
//!   `owner IS NULL OR owner = $worker` and sets `owner` in the same statement.
//! * "One open run per conversation" is a partial unique index, so it holds
//!   even across processes.
//! * Journal writes are `INSERT .. ON CONFLICT DO NOTHING`, then a read of the
//!   winner.
//! * Push configurations are claimed like runs (`FOR UPDATE SKIP LOCKED`, one statement) and
//!   written with `UPDATE .. WHERE version = $expected`; putting an id again is one
//!   `INSERT .. ON CONFLICT DO UPDATE` that bumps the version.
//! * A blob is written once (`INSERT .. ON CONFLICT DO NOTHING`): the bytes behind a digest never
//!   change, so a retried put is one no-op.
//!
//! No transaction is held open while agent code runs.
//!
//! # Driver
//!
//! The statements, the tables and the wire bytes are the ones `sqlx` wrote; only the driver
//! changed ([ADR 0053](../../docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)).
//! Statements are prepared once per connection (`prepare_cached`), time columns bind
//! `adam_core::time::Timestamp` directly through `postgres-types`' `with-jiff-0_2`, and the
//! migration and the notification listener take a connection out of the pool (`Object::take`)
//! so a session lock or a `LISTEN` never returns to it.

#[cfg(feature = "memory")]
mod memory;

#[cfg(feature = "memory")]
pub use memory::PgMemory;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use adam_core::store::{add_ttl, now, sched_at, storable, truncate_ms};
use adam_core::time::Timestamp;
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, ConversationScope, JournalEntry, Lease, NewPushConfig,
    NewRun, PushProgress, PushRecord, PushState, RunHeader, RunId, RunQuery, RunRecord, RunStatus,
    RunUpdate, Store, StoreActivity, StoreError, StoreResult,
};
use adam_error::ErrorClass;
use adam_postgres::{AdamSqlState, PgConfig, classify, classify_pool};
use async_trait::async_trait;
use deadpool_postgres::{ClientWrapper, Object, Pool};
use serde_json::Value;
use tokio_postgres::Row;
use tokio_postgres::types::{FromSql, ToSql};
use uuid::Uuid;

/// Current schema version written to the `<prefix>meta` table.
///
/// * 1: the first schema.
/// * 2: `runs.owner`, the worker a pinned claim ties a run to (see [`ClaimScope`]).
/// * 3: the `push` table (A2A push-notification configurations and their delivery progress) and
///   the index `ListTasks` reads runs by (`runs_list`).
/// * 4: the listing index becomes `runs_list_status` with `INCLUDE (status)`, so the listing's
///   status filter is answered from the index instead of the heap. An upgrade builds it beside the
///   version 3 `runs_list` (`CREATE INDEX CONCURRENTLY`) and drops that one only once the new one
///   is valid, so `runs` stays readable and writable for the whole build.
/// * 5, part 1: file bytes out of the run. `adam_blob` holds content-addressed bytes and
///   `adam_run_blob` the digests each run references (`ON DELETE CASCADE`); the upgrade is
///   metadata-only (two new tables and their indexes, no rewrite of `runs`).
/// * 5, part 2 (schema version 6): the head and the append-only body. `runs.head` is the v5 head
///   and `runs.head_version` the version it was written at (a head a **v4** commit did not rebuild
///   is stale and is not served, unless the state is the tombstone: then the head is the only
///   readable document and it is served); `adam_body` holds one row per transcript message, keyed
///   `(run_id, generation, idx)`, `ON DELETE CASCADE`. The upgrade is metadata-only.
/// * 7: the first version that carries the store's database functions
///   ([ADR 0082](../../docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md),
///   decision 10), created in the migration transaction after the tables they name. Slice P0
///   creates none: it is the step the later slices add functions to, and the server floor
///   ([`MIN_SERVER_VERSION_NUM`]). A start on a current schema runs no DDL, so a slice that adds,
///   changes or drops a function bumps this version again (8, 9, …); a function whose contract
///   changes gets a new name.
/// * 8: the served document is a column of the runs table, `served`, a **virtual** generated
///   column (ADR 0082, decision 12, slice P1): the head when it is a JSON object and either
///   current (`head_version = version`) or the state is the `null` tombstone, else the state. It
///   is computed when it is read, so adding it rewrites and stores nothing, and every read selects
///   it instead of repeating the expression. No function yet.
/// * 9: the claim is a function, `<prefix>claim_due` (ADR 0082, decision 1, slice P2): due, not
///   busy, lease free and the pinned owner, locked with `SKIP LOCKED`, leased and returned in claim
///   order, in one `BEGIN ATOMIC` body. Renewal and release stay inline.
/// * 10: the L2 memory's lessons, `<prefix>memory_lesson` ([ADR
///   0081](../../docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md),
///   decision 4). Created by **every** migration, whatever the `memory` feature says: a binary
///   built without the feature that stamps version 10 must not leave a feature-enabled binary on a
///   schema with no table. Indexed by `(scope, audience, updated DESC, root_cause)` where `state =
///   'active'`, the recall scan; `PgMemory` (feature `memory`) reads and writes it.
/// * 11: `journal.signature`, the runtime's signature of a journal entry ([ADR
///   0068](../../docs/decisions/0068-adam-signs-its-own-history.md), decision 2), nullable so a
///   journal written before it replays as it is. Additive and metadata-only: a fresh database gets
///   the column in its `CREATE TABLE`, a version 10 one from `ADD COLUMN IF NOT EXISTS`.
pub const SCHEMA_VERSION: i32 = 11;

/// The oldest server [`Store::migrate`] accepts, as PostgreSQL's `server_version_num`: 18.0, the
/// floor of [ADR 0082](../../docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md)
/// (decision 11). An older server is refused with [`StoreError::InvalidInput`] (class `Invalid`,
/// exit 78 in a binary) before any lock or DDL, so it is never half-migrated.
pub const MIN_SERVER_VERSION_NUM: i32 = 180_000;

/// How old a foreign attempt's body row must be before a commit may collect it: the insert→CAS gap
/// is milliseconds, and the runtime's default lease is 30 s, so five minutes separates a dead
/// attempt from a live one.
const BODY_ORPHAN_GRACE: jiff::SignedDuration = jiff::SignedDuration::from_mins(5);

/// How old a superseded body generation must be before a commit collects it: a reader that opened
/// the old head keeps a grace period, and the generation a head names is never collected.
const BODY_GC_GRACE: jiff::SignedDuration = jiff::SignedDuration::from_hours(1);

/// Purge deletes in batches of this many runs (plus their journals).
const PURGE_BATCH: i64 = 500;

pub use adam_postgres::{
    DEFAULT_POOL_SIZE, MAX_POOL_SIZE, MAX_STATEMENT_TIMEOUT_MS, MIN_POOL_SIZE, PoolSettings,
};

const PUSH_COLUMNS: &str = "run_id, id, agent, owner, config, cursor, state, attempts, last_error, next_attempt_at, version, created_at, updated_at";

/// The record a **reader** sees in the contract release (ADR 0055): the `served` column, the
/// current head when the store has one (`head_version = version`), the whole state otherwise (a v4
/// run, or a head a later commit did not rebuild). No read here touches a body row;
/// `Runtime::state` joins the head with the generation it names.
///
/// The rule is the column's expression ([`SERVED_EXPRESSION`]), written once beside the data
/// (ADR 0082, decision 12), so every read, inline or in a later function, serves the same
/// document. [`run_from_row`] decodes it into the record's `state`; no read selects the stored
/// `state` column itself.
///
/// `prefix` is the table alias a statement needs (`""` for a plain `SELECT`, `"r."` for the
/// `UPDATE ... FROM` of a claim).
fn served_columns(prefix: &str) -> String {
    let p = prefix;
    format!(
        "{p}id, {p}agent, {p}conversation_id, {p}parent_id, {p}status, {p}served, \
         {p}wake_at, {p}version, {p}created_at, {p}updated_at"
    )
}

/// The expression of the `served` column (schema version 8).
///
/// A **tombstoned** run whose head is behind the version (a pre-S3 process failed a converted run
/// with `state = null`, no head and the version bumped) serves the head: it is the only readable
/// document, and serving it is the one-line repair. `jsonb_typeof(head) = 'object'` is the test for
/// "a head": a JSONB `null` is not one. A `NULL` `head_version` leaves the condition unknown, so a
/// run with no head serves its state.
///
/// A virtual generated column may use only built-in, immutable functions and operators: the
/// server refuses the `ALTER TABLE` otherwise, so a migration that succeeds is the proof that
/// `jsonb_typeof` and these `=` operators qualify. The column depends on `head`, `head_version`,
/// `version` and `state`: a migration that alters one of them drops and recreates the column in
/// the same transaction.
///
/// **A change to this expression is not applied by editing it.** The column is added with
/// `ADD COLUMN IF NOT EXISTS`, which leaves an existing column as it is, so a database at
/// version 8 would keep the old expression. A change bumps [`SCHEMA_VERSION`] and adds
/// `ALTER TABLE <prefix>runs ALTER COLUMN served SET EXPRESSION AS (..)` to the migration; on a
/// virtual column that rewrites no row (*verified 2026-11-27* on 18.7: the table's file node is
/// unchanged and the new expression is served). `tests/migrate.rs` holds the stored expression
/// (`pg_get_expr`) equal to this one after an upgrade.
const SERVED_EXPRESSION: &str = "CASE WHEN jsonb_typeof(head) = 'object' \
                                       AND (head_version = version OR state = 'null'::jsonb) \
                                  THEN head ELSE state END";

/// What `create_run` and `commit_run` return: the record's metadata without `state`. The caller
/// wrote the state, and a `RETURNING` that echoed it would parse the largest column back on every
/// transition.
const RUN_METADATA_COLUMNS: &str =
    "id, agent, conversation_id, parent_id, status, wake_at, version, created_at, updated_at";

/// What [`Store::run_header`] reads: the record's metadata and the lease, never `state`.
const RUN_HEADER_COLUMNS: &str = "id, agent, conversation_id, parent_id, status, wake_at, version, created_at, updated_at, lease_until";

/// A [`Store`] backed by PostgreSQL ([18 or later](MIN_SERVER_VERSION_NUM)).
#[derive(Clone, Debug)]
pub struct PgStore {
    pool: Pool,
    sql: Sql,
    /// The database itself, for what cannot go through a transaction-mode pooler: the migration's
    /// session advisory lock. `None`: the pool's own URL.
    direct: Option<PgConfig>,
    /// `SET LOCAL statement_timeout` in each transaction, milliseconds; `0` sets none.
    statement_timeout_ms: u64,
}

/// A pooled connection that applies the store's statement timeout per transaction.
///
/// With no timeout it is the pooled connection itself. With one, a statement that would run on its
/// own runs in a transaction that starts with `SET LOCAL statement_timeout`, so nothing is left on
/// the session (a pooler in transaction mode drops start-up options and shares sessions).
struct Conn {
    object: Object,
    timeout_ms: u64,
}

impl std::ops::Deref for Conn {
    type Target = ClientWrapper;
    fn deref(&self) -> &ClientWrapper {
        &self.object
    }
}

impl Conn {
    /// Open a transaction with the statement timeout set for it.
    async fn transaction(
        &mut self,
    ) -> Result<deadpool_postgres::Transaction<'_>, tokio_postgres::Error> {
        let timeout = self.timeout_ms;
        let tx = self.object.transaction().await?;
        if timeout > 0 {
            tx.batch_execute(&format!("SET LOCAL statement_timeout = {timeout}"))
                .await?;
        }
        Ok(tx)
    }

    async fn query_one(
        &mut self,
        stmt: &tokio_postgres::Statement,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Row, tokio_postgres::Error> {
        if self.timeout_ms == 0 {
            return self.object.query_one(stmt, params).await;
        }
        let tx = self.transaction().await?;
        let row = tx.query_one(stmt, params).await?;
        tx.commit().await?;
        Ok(row)
    }

    async fn query_opt(
        &mut self,
        stmt: &tokio_postgres::Statement,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<Row>, tokio_postgres::Error> {
        if self.timeout_ms == 0 {
            return self.object.query_opt(stmt, params).await;
        }
        let tx = self.transaction().await?;
        let row = tx.query_opt(stmt, params).await?;
        tx.commit().await?;
        Ok(row)
    }

    async fn query(
        &mut self,
        stmt: &tokio_postgres::Statement,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, tokio_postgres::Error> {
        if self.timeout_ms == 0 {
            return self.object.query(stmt, params).await;
        }
        let tx = self.transaction().await?;
        let rows = tx.query(stmt, params).await?;
        tx.commit().await?;
        Ok(rows)
    }

    async fn execute(
        &mut self,
        stmt: &tokio_postgres::Statement,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, tokio_postgres::Error> {
        if self.timeout_ms == 0 {
            return self.object.execute(stmt, params).await;
        }
        let tx = self.transaction().await?;
        let n = tx.execute(stmt, params).await?;
        tx.commit().await?;
        Ok(n)
    }
}

impl PgStore {
    /// Connect with a default pool ([`PoolSettings::default`]: 16 connections) and open a
    /// connection to check the database answers. No environment variable is read: the host passes
    /// its settings to [`from_settings`](Self::from_settings). Call [`Store::migrate`] before first
    /// use.
    pub async fn connect(url: &str) -> StoreResult<Self> {
        Self::connect_with_pool_size(url, DEFAULT_POOL_SIZE).await
    }

    /// Connect with a pool of exactly `max_connections` ([`MIN_POOL_SIZE`] to
    /// [`MAX_POOL_SIZE`]). Call [`Store::migrate`] before first use.
    pub async fn connect_with_pool_size(url: &str, max_connections: u32) -> StoreResult<Self> {
        let store = Self::connect_lazy_with_pool_size(url, max_connections)?;
        store.ping().await?;
        Ok(store)
    }

    /// Like [`connect`](Self::connect), but opens no connection yet: the first use does.
    /// Fails on a URL the driver cannot parse.
    pub fn connect_lazy(url: &str) -> StoreResult<Self> {
        Self::connect_lazy_with_pool_size(url, DEFAULT_POOL_SIZE)
    }

    /// [`connect_lazy`](Self::connect_lazy) with an explicit pool size.
    fn connect_lazy_with_pool_size(url: &str, max_connections: u32) -> StoreResult<Self> {
        let config = PgConfig::parse(url)?;
        Self::from_config(config, max_connections)
    }

    /// Use an already parsed [`PgConfig`] with a pool of `max_connections` and every other setting
    /// at its default. Opens no connection.
    pub fn from_config(config: PgConfig, max_connections: u32) -> StoreResult<Self> {
        Self::from_settings(config, None, &PoolSettings::with_max(max_connections))
    }

    /// Use an already parsed [`PgConfig`] and the pool `settings` the host read.
    ///
    /// `direct` is the database itself, for what a transaction-mode pooler cannot carry: the
    /// migration's session advisory lock (the notification listener's connection is the caller's,
    /// see `PgNotify::new`). `None` uses `config`. The statement timeout in `settings` is applied
    /// as `SET LOCAL` in each transaction this store opens, never as a start-up option. Opens no
    /// connection; starts the pool's maintenance task when the settings need one and a Tokio
    /// runtime is running.
    pub fn from_settings(
        config: PgConfig,
        direct: Option<PgConfig>,
        settings: &PoolSettings,
    ) -> StoreResult<Self> {
        settings
            .validate()
            .map_err(|e| StoreError::InvalidInput(e.to_string()))?;
        let pool = config.pool_with(settings)?;
        adam_postgres::spawn_maintenance(&pool, settings);
        let mut store = Self::from_pool(pool);
        store.direct = direct;
        store.statement_timeout_ms = settings.statement_timeout_ms;
        Ok(store)
    }

    async fn conn(&self) -> StoreResult<Conn> {
        let object = self.pool.get().await.map_err(classify_pool)?;
        Ok(Conn {
            object,
            timeout_ms: self.statement_timeout_ms,
        })
    }

    /// Open a connection now, to learn whether the database answers.
    pub async fn ping(&self) -> StoreResult<()> {
        let mut client = self.conn().await?;
        let stmt = client.prepare_cached("SELECT 1").await.map_err(classify)?;
        client.query_one(&stmt, &[]).await.map_err(classify)?;
        Ok(())
    }

    /// Use an existing pool, e.g. the one your app already has.
    ///
    /// Sizing is the caller's: a pool of one connection serializes every store call (see
    /// [`MIN_POOL_SIZE`]).
    pub fn from_pool(pool: Pool) -> Self {
        Self::build(pool, "adam_".to_owned(), None, 0)
    }

    /// Use a different table-name prefix (default `adam_`), e.g. to host
    /// several isolated environments in one database. Only `[a-z0-9_]` is
    /// allowed, starting with a letter or underscore.
    pub fn with_table_prefix(self, prefix: &str) -> StoreResult<Self> {
        check_table_prefix(prefix)?;
        Ok(Self::build(
            self.pool,
            prefix.to_owned(),
            self.direct,
            self.statement_timeout_ms,
        ))
    }

    /// The pool this store uses, e.g. to build the notification publisher on it.
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    fn build(
        pool: Pool,
        prefix: String,
        direct: Option<PgConfig>,
        statement_timeout_ms: u64,
    ) -> Self {
        let sql = Sql::new(&prefix);
        Self {
            pool,
            sql,
            direct,
            statement_timeout_ms,
        }
    }

    /// The migration proper, on the connection that holds the session advisory lock.
    ///
    /// Steady-state starts take no table lock (even a no-op `ALTER TABLE` or `CREATE INDEX IF NOT
    /// EXISTS` does), which is why a start cannot deadlock with live traffic: a current schema
    /// returns before any DDL.
    async fn migrate_locked(&self, client: &mut ClientWrapper) -> StoreResult<()> {
        let stmt = client
            .prepare_cached("SELECT to_regclass($1) IS NOT NULL")
            .await
            .map_err(classify)?;
        let meta_exists: bool = client
            .query_one(&stmt, &[&self.sql.meta_table])
            .await
            .map_err(classify)
            .and_then(|row| decode_at(&row, 0))?;
        if meta_exists {
            let stmt = client
                .prepare_cached(&self.sql.schema_version)
                .await
                .map_err(classify)?;
            let stored: Option<String> = client
                .query_opt(&stmt, &[])
                .await
                .map_err(classify)?
                .map(|row| decode_at(&row, 0))
                .transpose()?;
            let stored = stored.and_then(|v| v.parse::<i32>().ok());
            if stored >= Some(SCHEMA_VERSION) {
                return Ok(());
            }
            // The listing index is replaced outside the transaction: `CONCURRENTLY` cannot run in
            // one, and the non-concurrent pair would hold `ACCESS EXCLUSIVE` on `runs` for the
            // whole build. A version 4 database already has it.
            if stored.is_none_or(|v| v < 4) {
                self.upgrade_listing_index(client).await?;
            }
            // Schema version 5, part 1: the blob tables. Their own step, so a version 4 start does
            // not re-check the listing index and a version 5 start does neither.
            if stored == Some(4) {
                self.upgrade_blobs(client).await?;
            }
            // Schema version 5, part 2 (schema version 6): the head columns and the body table.
            // Gated on the version, not on the blob step: a database stamped 5 already has the
            // blob tables but no head or body.
            if stored.is_none_or(|v| v < 6) {
                self.upgrade_body(client).await?;
            }
        }
        let tx = client.transaction().await.map_err(classify)?;
        // Serialize concurrent migrations; CREATE .. IF NOT EXISTS alone can still race on the
        // catalog. Re-entrant for this session, which already holds the session lock; a migrator of
        // an older release takes only this lock, so it is excluded too.
        let stmt = tx
            .prepare_cached("SELECT pg_advisory_xact_lock(hashtext($1))")
            .await
            .map_err(classify)?;
        tx.execute(&stmt, &[&self.sql.migrate_lock])
            .await
            .map_err(classify)?;
        for stmt in &self.sql.migrate {
            tx.batch_execute(stmt).await.map_err(classify)?;
        }
        tx.commit().await.map_err(classify)
    }

    /// Schema version 3 -> 4, without blocking traffic on `runs`.
    ///
    /// The version 3 listing index is replaced by [`Sql::listing_index`]: the new one is built with
    /// `CREATE INDEX CONCURRENTLY` and the old one dropped the same way. Both take only
    /// `SHARE UPDATE EXCLUSIVE`, which reads and writes do not conflict with; the non-concurrent
    /// pair took `ACCESS EXCLUSIVE` for the drop and `SHARE` for the build, inside the migration
    /// transaction, so every read and write queued behind the whole build. Neither concurrent
    /// statement can run in a transaction block, which is why this runs before one is opened.
    ///
    /// Idempotent: `IF NOT EXISTS` and the validity check make a crash between the statements
    /// re-run cleanly, and a build that failed leaves an INVALID index, which is dropped and
    /// rebuilt rather than kept. The old index is dropped only after the new one is valid, so a
    /// listing always has one; the new index has the same key columns, and an older release does
    /// not name an index, so its queries keep using it across a rolling upgrade.
    async fn upgrade_listing_index(&self, client: &mut ClientWrapper) -> StoreResult<()> {
        let stmt = client
            .prepare_cached("SELECT to_regclass($1) IS NOT NULL")
            .await
            .map_err(classify)?;
        let runs: bool = client
            .query_one(&stmt, &[&self.sql.runs_table])
            .await
            .map_err(classify)
            .and_then(|row| decode_at(&row, 0))?;
        if !runs {
            // A fresh database: the transaction below creates the table and the index.
            return Ok(());
        }
        let stmt = client
            .prepare_cached(&self.sql.listing_index_state)
            .await
            .map_err(classify)?;
        let valid: Option<bool> = client
            .query_opt(&stmt, &[&self.sql.listing_index])
            .await
            .map_err(classify)?
            .map(|row| decode_at(&row, 0))
            .transpose()?;
        if valid == Some(false) {
            // A concurrent build that failed leaves an INVALID index, and `IF NOT EXISTS` would
            // keep it for ever: drop it and build again.
            client
                .batch_execute(&self.sql.drop_listing_index)
                .await
                .map_err(classify)?;
        }
        if valid != Some(true) {
            client
                .batch_execute(&self.sql.create_listing_index)
                .await
                .map_err(classify)?;
        }
        client
            .batch_execute(&self.sql.drop_v3_listing_index)
            .await
            .map_err(classify)?;
        Ok(())
    }

    /// Schema version 4 -> 5, part 1: the blob tables.
    ///
    /// Metadata-only: two new tables, their indexes and a foreign key from a table that is empty on
    /// a version 4 database. The only lock it takes on `runs` is the `SHARE ROW EXCLUSIVE` a new
    /// foreign key holds for the length of this transaction; no row is rewritten. Its own step,
    /// gated on `stored == Some(4)`, so a version 4 start neither re-checks the version 4 listing
    /// index nor pays for its `CONCURRENTLY` inspection.
    ///
    /// Idempotent: `IF NOT EXISTS` everywhere, so a crash between statements re-runs cleanly.
    async fn upgrade_blobs(&self, client: &mut ClientWrapper) -> StoreResult<()> {
        let tx = client.transaction().await.map_err(classify)?;
        // The same advisory lock the migration transaction takes: re-entrant for this session,
        // which holds the session lock already, and it still excludes a migrator of another
        // release.
        let stmt = tx
            .prepare_cached("SELECT pg_advisory_xact_lock(hashtext($1))")
            .await
            .map_err(classify)?;
        tx.execute(&stmt, &[&self.sql.migrate_lock])
            .await
            .map_err(classify)?;
        for stmt in &self.sql.migrate_blobs {
            tx.batch_execute(stmt).await.map_err(classify)?;
        }
        tx.commit().await.map_err(classify)
    }

    /// Schema version 5 part 2 (schema version 6): the head columns and the body table.
    ///
    /// Metadata-only: two nullable columns on `runs` (`ADD COLUMN` without a default is a catalog
    /// change) and one new table with its index and a foreign key. Idempotent everywhere.
    async fn upgrade_body(&self, client: &mut ClientWrapper) -> StoreResult<()> {
        let tx = client.transaction().await.map_err(classify)?;
        let stmt = tx
            .prepare_cached("SELECT pg_advisory_xact_lock(hashtext($1))")
            .await
            .map_err(classify)?;
        tx.execute(&stmt, &[&self.sql.migrate_lock])
            .await
            .map_err(classify)?;
        for stmt in &self.sql.migrate_body {
            tx.batch_execute(stmt).await.map_err(classify)?;
        }
        tx.commit().await.map_err(classify)
    }

    fn map_write_err(
        &self,
        err: tokio_postgres::Error,
        run: RunId,
        agent: &str,
        conversation: Option<&str>,
    ) -> StoreError {
        if let Some(db) = err.as_db_error() {
            let code = db.code().code();
            let constraint = db.constraint().unwrap_or_default();
            if code == "23505" {
                if constraint == self.sql.open_conversation_index {
                    return StoreError::ConversationBusy {
                        agent: agent.to_owned(),
                        conversation_id: conversation.unwrap_or_default().to_owned(),
                    };
                }
                if constraint == self.sql.runs_pkey {
                    return StoreError::AlreadyExists(run);
                }
            }
            if code == "23503" {
                return StoreError::NotFound(run);
            }
            if matches!(code, "22P05" | "22021") {
                return StoreError::InvalidInput(
                    "PostgreSQL cannot store a character of this value (a NUL in JSONB, or a \
                     character the database encoding cannot hold): a NUL is a bug, since \
                     adam_core::storable replaces it before every write"
                        .into(),
                );
            }
        }
        classify(err)
    }
}

/// What a call knows when one of the store's functions refuses with an `AD` SQLSTATE: the run it
/// names, the version a commit expected, and the journal step a `journal_put` asked for.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "P4 and P5 of ADR 0082 raise the codes; P0 builds the mapping"
    )
)]
#[derive(Clone, Copy, Debug)]
struct Call<'a> {
    run: RunId,
    /// The version a commit expected; `0` for a call that expects none.
    expected: u64,
    /// The step a journal append asked for: its sequence number and its name.
    step: Option<(u64, &'a str)>,
}

/// The [`StoreError`] one of adam's own SQLSTATEs stands for (ADR 0082, decision 4; the codes and
/// their classes are `adam_postgres::AdamSqlState`), or the driver's error back when it carries
/// none of them, for the caller's own mapping.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "P4 and P5 of ADR 0082 raise the codes; P0 builds the mapping"
    )
)]
fn refused(
    err: tokio_postgres::Error,
    call: Call<'_>,
) -> Result<StoreError, tokio_postgres::Error> {
    let built = match (AdamSqlState::of(&err), err.as_db_error()) {
        (Some(state), Some(db)) => refusal(state, db.message(), db.detail(), call),
        _ => return Err(err),
    };
    // An `AD002` outside a journal append has no step to name: its class is still the table's.
    Ok(built.unwrap_or_else(|| classify(err)))
}

/// [`refused`]'s table, apart from the driver: the variant each code is, built from the error's
/// message and `DETAIL`. `None` for a non-determinism the call cannot describe (no step).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "P4 and P5 of ADR 0082 raise the codes; P0 builds the mapping"
    )
)]
fn refusal(
    state: AdamSqlState,
    message: &str,
    detail: Option<&str>,
    call: Call<'_>,
) -> Option<StoreError> {
    Some(match state {
        AdamSqlState::InvalidInput => StoreError::InvalidInput(message.to_owned()),
        AdamSqlState::NonDeterminism => {
            let (seq, requested) = call.step?;
            StoreError::NonDeterminism {
                run: call.run,
                seq,
                recorded: detail.unwrap_or_default().to_owned(),
                requested: requested.to_owned(),
            }
        }
        AdamSqlState::Corrupt => StoreError::Corrupt(message.to_owned()),
        // A live attempt's differing body row: the version did not move, as the Rust body write
        // reports it today.
        AdamSqlState::Conflict => StoreError::Conflict {
            run: call.run,
            expected: call.expected,
            actual: call.expected,
        },
    })
}

/// The rule of every table-name prefix: only `[a-z0-9_]`, at most 40 characters, not starting
/// with a digit. Shared by [`PgStore::with_table_prefix`] and `PgMemory::with_table_prefix`.
pub(crate) fn check_table_prefix(prefix: &str) -> StoreResult<()> {
    let valid = !prefix.is_empty()
        && prefix.len() <= 40
        && prefix
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !prefix.starts_with(|c: char| c.is_ascii_digit());
    if valid {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(format!(
            "invalid table prefix {prefix:?}"
        )))
    }
}

/// The advisory-lock key every migrator of this prefix takes: the migration transaction of
/// [`Store::migrate`] and `PgMemory::migrate`'s memory DDL (feature `memory`) are serialised by it.
pub(crate) fn migrate_lock_key(p: &str) -> String {
    format!("adam-rs:migrate:{p}")
}

/// The DDL of `<prefix>memory_lesson` (schema version 10, ADR 0081's L2): the table of L2 lessons
/// and the partial index a recall scans. In **every** migration ([`Sql::migrate`]), whatever the
/// `memory` feature says, and run alone by `PgMemory::migrate` (feature `memory`), under
/// [`migrate_lock_key`]'s lock. Every constraint and the index carry the table prefix, like the
/// rest of the schema.
pub(crate) fn memory_lesson_ddl(p: &str) -> Vec<Arc<str>> {
    let t = format!("{p}memory_lesson");
    [
        format!(
            "CREATE TABLE IF NOT EXISTS {t} (
                scope      TEXT        NOT NULL,
                audience   TEXT        NOT NULL,
                root_cause TEXT        NOT NULL COLLATE \"C\",
                remedy     TEXT        NOT NULL,
                rationale  TEXT        NOT NULL,
                anchors    JSONB       NOT NULL,
                sources    JSONB       NOT NULL,
                review     TEXT        NOT NULL,
                state      TEXT        NOT NULL,
                created    TIMESTAMPTZ NOT NULL,
                updated    TIMESTAMPTZ NOT NULL,
                retired_at TIMESTAMPTZ,
                CONSTRAINT {p}memory_lesson_pkey PRIMARY KEY (scope, audience, root_cause),
                CONSTRAINT {p}memory_lesson_state CHECK (state IN ('proposed', 'active', 'retired'))
            )"
        ),
        // The recall scan: one scope and audience's active lessons, the freshest first.
        format!(
            "CREATE INDEX IF NOT EXISTS {p}memory_lesson_active ON {t} (scope, audience, updated DESC, root_cause)
             WHERE state = 'active'"
        ),
    ]
    .into_iter()
    .map(Arc::from)
    .collect()
}

/// SQL text with table names baked in, built once per store.
#[derive(Clone, Debug)]
struct Sql {
    runs_pkey: String,
    open_conversation_index: String,
    migrate: Vec<Arc<str>>,
    /// Schema version 5 part 1's DDL: the blob tables, run on their own in `upgrade_blobs`.
    migrate_blobs: Vec<Arc<str>>,
    /// Schema version 5 part 2's DDL (schema version 6): the head columns and the body table, run
    /// on their own in `upgrade_body`.
    migrate_body: Vec<Arc<str>>,
    /// The meta table's name with the prefix, bound to `to_regclass` before it is read.
    meta_table: String,
    /// The runs table's name with the prefix, checked before the listing index is built.
    runs_table: String,
    /// The advisory-lock key every migrator of this prefix takes.
    migrate_lock: String,
    /// The listing index (schema version 4) and the SQL that builds, drops and inspects it.
    listing_index: String,
    listing_index_state: Arc<str>,
    create_listing_index: Arc<str>,
    drop_listing_index: Arc<str>,
    drop_v3_listing_index: Arc<str>,
    schema_version: Arc<str>,
    insert_run: Arc<str>,
    load_run: Arc<str>,
    load_head: Arc<str>,
    run_header: Arc<str>,
    load_version: Arc<str>,
    commit_run: Arc<str>,
    commit_run_head: Arc<str>,
    commit_context: Arc<str>,
    body_insert: Arc<str>,
    body_conflicts: Arc<str>,
    body_collect: Arc<str>,
    body_list: Arc<str>,
    gc_body: Arc<str>,
    open_run: Arc<str>,
    journal_get: Arc<str>,
    journal_insert: Arc<str>,
    journal_list: Arc<str>,
    claim_due: Arc<str>,
    renew_lease: Arc<str>,
    release_lease: Arc<str>,
    lease_until: Arc<str>,
    activity: Arc<str>,
    purge: Arc<str>,
    list_prefix: Arc<str>,
    list_exact: Arc<str>,
    count_prefix: Arc<str>,
    count_exact: Arc<str>,
    push_put: Arc<str>,
    push_list: Arc<str>,
    push_delete: Arc<str>,
    push_claim: Arc<str>,
    push_commit: Arc<str>,
    push_version: Arc<str>,
    put_blob: Arc<str>,
    get_blob: Arc<str>,
    blob_exists: Arc<str>,
    commit_blobs: Arc<str>,
    purge_blobs: Arc<str>,
}

impl Sql {
    fn new(p: &str) -> Self {
        let runs = format!("{p}runs");
        let journal = format!("{p}journal");
        let meta = format!("{p}meta");
        let push = format!("{p}push");
        let runs_pkey = format!("{p}runs_pkey");
        let open_conversation_index = format!("{p}runs_open_conversation");
        // Schema version 4's listing index, and the name schema version 3 gave it. The new name is
        // what lets the upgrade build it beside the old one and drop that one only afterwards.
        let runs_list = format!("{p}runs_list_status");
        let runs_list_v3 = format!("{p}runs_list");
        let statuses = "'runnable', 'parked', 'done', 'failed'";
        // Schema version 5, part 1: file bytes out of the run. `adam_blob` is global and
        // content-addressed; `adam_run_blob` is the append-only set of digests a run references, and
        // cascades with it. Both are also in `migrate`, for a fresh database; `upgrade_blobs` runs
        // this list on its own for a version 4 one.
        let blob = format!("{p}blob");
        let run_blob = format!("{p}run_blob");
        // Schema version 5, part 2 (schema version 6): the head is a column on `runs` (written by
        // the commit that built it, with its version); the body is one row per message of one
        // generation, keyed by position.
        let body = format!("{p}body");
        let migrate_body: Vec<Arc<str>> = [
            format!("ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS head JSONB"),
            format!("ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS head_version BIGINT"),
            format!(
                "CREATE TABLE IF NOT EXISTS {body} (
                    run_id      UUID        NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    generation  UUID        NOT NULL,
                    idx         INTEGER     NOT NULL CHECK (idx >= 0),
                    message     JSONB       NOT NULL,
                    writer      UUID        NOT NULL,
                    written_at  TIMESTAMPTZ NOT NULL,
                    PRIMARY KEY (run_id, generation, idx)
                )"
            ),
            // The body GC: superseded generations written before the cutoff.
            format!("CREATE INDEX IF NOT EXISTS {p}body_written ON {body} (written_at)"),
        ]
        .into_iter()
        .map(Arc::from)
        .collect();
        let migrate_blobs: Vec<Arc<str>> = [
            format!(
                "CREATE TABLE IF NOT EXISTS {blob} (
                    digest      TEXT        NOT NULL CHECK (digest ~ '^[0-9a-f]{{64}}$'),
                    bytes       BYTEA       NOT NULL,
                    size        BIGINT      NOT NULL CHECK (size = octet_length(bytes)),
                    created_at  TIMESTAMPTZ NOT NULL,
                    CONSTRAINT {p}blob_pkey PRIMARY KEY (digest)
                )"
            ),
            format!("CREATE INDEX IF NOT EXISTS {p}blob_gc ON {blob} (created_at)"),
            format!(
                "CREATE TABLE IF NOT EXISTS {run_blob} (
                    run_id  UUID NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    digest  TEXT NOT NULL,
                    CONSTRAINT {p}run_blob_pkey PRIMARY KEY (run_id, digest)
                )"
            ),
            // The GC asks "does any run still reference this digest"; the primary key is
            // `(run_id, digest)`, so it needs its own index.
            format!("CREATE INDEX IF NOT EXISTS {p}run_blob_digest ON {run_blob} (digest)"),
        ]
        .into_iter()
        .map(Arc::from)
        .collect();
        let mut migrate: Vec<Arc<str>> = [
            format!(
                "CREATE TABLE IF NOT EXISTS {meta} (
                    key   TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                )"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {runs} (
                    id              UUID        NOT NULL,
                    agent           TEXT        NOT NULL,
                    conversation_id TEXT,
                    parent_id       UUID,
                    status          TEXT        NOT NULL CHECK (status IN ({statuses})),
                    state           JSONB       NOT NULL,
                    wake_at         TIMESTAMPTZ,
                    sched_at        TIMESTAMPTZ,
                    version         BIGINT      NOT NULL CHECK (version > 0),
                    lease_owner     TEXT,
                    lease_until     TIMESTAMPTZ,
                    owner           TEXT,
                    head            JSONB,
                    head_version    BIGINT,
                    created_at      TIMESTAMPTZ NOT NULL,
                    updated_at      TIMESTAMPTZ NOT NULL,
                    CONSTRAINT {runs_pkey} PRIMARY KEY (id)
                )"
            ),
            // Schema version 2 -> 3: A2A push-notification configurations. Created before the
            // statements below that lock `runs` exclusively, so a migration takes its locks in the
            // order a `push_put` does (the push table, then the run it references) and the two
            // cannot deadlock.
            format!(
                "CREATE TABLE IF NOT EXISTS {push} (
                    run_id          UUID        NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    id              TEXT        NOT NULL,
                    agent           TEXT        NOT NULL,
                    owner           TEXT        NOT NULL,
                    config          JSONB       NOT NULL,
                    cursor          JSONB       NOT NULL,
                    state           TEXT        NOT NULL CHECK (state IN ('active', 'done', 'gave_up')),
                    attempts        INTEGER     NOT NULL CHECK (attempts >= 0),
                    last_error      TEXT,
                    next_attempt_at TIMESTAMPTZ NOT NULL,
                    version         BIGINT      NOT NULL CHECK (version > 0),
                    lease_owner     TEXT,
                    lease_until     TIMESTAMPTZ,
                    created_at      TIMESTAMPTZ NOT NULL,
                    updated_at      TIMESTAMPTZ NOT NULL,
                    PRIMARY KEY (run_id, id)
                )"
            ),
            // Claiming: due active configs per agent, earliest first.
            format!(
                "CREATE INDEX IF NOT EXISTS {p}push_due ON {push} (agent, next_attempt_at, run_id, id)
                 WHERE state = 'active'"
            ),
            // Schema version 1 -> 2: tables made by version 1 have no owner column.
            format!("ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS owner TEXT"),
            // Claiming: due runs per agent, earliest first.
            format!(
                "CREATE INDEX IF NOT EXISTS {p}runs_due ON {runs} (agent, sched_at, id)
                 WHERE sched_at IS NOT NULL"
            ),
            // At most one open run per conversation, enforced by the database.
            format!(
                "CREATE UNIQUE INDEX IF NOT EXISTS {open_conversation_index}
                 ON {runs} (agent, conversation_id)
                 WHERE conversation_id IS NOT NULL AND status IN ('runnable', 'parked')"
            ),
            // Retention sweeps.
            format!(
                "CREATE INDEX IF NOT EXISTS {p}runs_finished ON {runs} (agent, updated_at)
                 WHERE status IN ('done', 'failed')"
            ),
            format!("CREATE INDEX IF NOT EXISTS {p}runs_parent ON {runs} (parent_id) WHERE parent_id IS NOT NULL"),
            // Listing an owner's runs, newest first (`ListTasks`): the conversation id is compared
            // in the "C" collation, so that a prefix is a range the index can serve. `status` is
            // included so a status filter is answered from the index. A fresh database gets it
            // here; a version 3 database gets it from `upgrade_listing_index`, which builds it
            // concurrently under this name and drops the version 3 index only afterwards.
            format!(
                "CREATE INDEX IF NOT EXISTS {runs_list}
                 ON {runs} (agent, (conversation_id COLLATE \"C\"), updated_at DESC, id DESC)
                 INCLUDE (status)
                 WHERE conversation_id IS NOT NULL"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {journal} (
                    run_id      UUID        NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    seq         BIGINT      NOT NULL CHECK (seq >= 0),
                    name        TEXT        NOT NULL,
                    ok          BOOLEAN     NOT NULL,
                    payload     JSONB       NOT NULL,
                    recorded_at TIMESTAMPTZ NOT NULL,
                    signature   TEXT,
                    PRIMARY KEY (run_id, seq)
                )"
            ),
            // Schema version 11 (ADR 0068, decision 2): the runtime's signature of a journal entry,
            // nullable so a journal written before the feature replays as it is. A fresh database
            // gets the column above, **last**, because a version 10 one gets it here, at the end:
            // a fresh and an upgraded table end with the same columns in the same order.
            format!("ALTER TABLE {journal} ADD COLUMN IF NOT EXISTS signature TEXT"),
        ]
        .into_iter()
        .map(Arc::from)
        .collect();
        migrate.extend(migrate_blobs.iter().cloned());
        migrate.extend(migrate_body.iter().cloned());
        // Schema version 8 (ADR 0082, decision 12, slice P1): the served document as a virtual
        // generated column, after the head columns it reads. A catalog change only: a virtual
        // column is computed when it is read, so `ADD COLUMN` rewrites no row; it holds
        // `ACCESS EXCLUSIVE` on `runs` until the migration commits, as the other `ADD COLUMN`s of
        // this list do. A fresh database gets it here too, so a fresh and an upgraded table end
        // with the same columns in the same order. `IF NOT EXISTS` keeps a re-run a no-op, and so
        // never changes the expression of an existing column: a change to `SERVED_EXPRESSION` is
        // a version bump with `ALTER COLUMN served SET EXPRESSION AS (..)` (see its doc).
        migrate.push(Arc::from(format!(
            "ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS served JSONB
                 GENERATED ALWAYS AS ({SERVED_EXPRESSION}) VIRTUAL"
        )));
        // Schema version 7 and later (ADR 0082, decision 10): the store's functions, after every
        // table they name and before the version row, in the migration transaction. Rules:
        // * each is one statement, sent whole by `batch_execute` (one simple-protocol message), so
        //   the server parses a `BEGIN ATOMIC` body itself; never split this list on `;`;
        // * `CREATE OR REPLACE FUNCTION {p}<name>`, the table prefix in the name; `LANGUAGE sql`
        //   with a `BEGIN ATOMIC` or `RETURN` body for plain SQL, PL/pgSQL with
        //   `SET search_path FROM CURRENT` for control flow, a fresh snapshot or a `RAISE`;
        //   `SECURITY INVOKER` (the default); a refusal raises one of `adam_postgres::AdamSqlState`;
        // * a start on a current schema runs none of this, so adding, changing or dropping one
        //   bumps `SCHEMA_VERSION`; a changed contract is a new name, the old one dropped a
        //   release later; a column a SQL-standard body reads is altered only by dropping and
        //   recreating the function in the same transaction;
        // * `tests/functions.rs` lists every function and calls it on a fresh database.
        // Slices P0 and P1 create none (P1 adds the `served` column, above); P2 adds the claim.
        let migrate_functions: Vec<Arc<str>> = vec![Arc::from(claim_due_function(p, &runs))];
        migrate.extend(migrate_functions);
        // Schema version 10 (ADR 0081's L2): the memory lesson table, in every migration whatever
        // the `memory` feature says (see [`memory_lesson_ddl`]), before the version row. A fresh
        // database and an upgrade end with the same tables.
        migrate.extend(memory_lesson_ddl(p));
        // Record the version, and raise it from an older one. Never lower it: a process
        // running an older release must not undo a newer one's migration.
        migrate.push(Arc::from(format!(
            "INSERT INTO {meta} (key, value) VALUES ('schema_version', '{SCHEMA_VERSION}')
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value
              WHERE {meta}.value::INT < EXCLUDED.value::INT"
        )));
        Self {
            migrate,
            migrate_blobs,
            migrate_body,
            meta_table: meta.clone(),
            runs_table: runs.clone(),
            migrate_lock: migrate_lock_key(p),
            listing_index: runs_list.clone(),
            // `to_regclass` resolves the unqualified name through the search path, like every
            // other statement here, so two deployments that share a database with the same prefix
            // in different schemas each inspect their own index (a `pg_class.relname` match would
            // read whichever came first).
            listing_index_state: Arc::from(
                "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)",
            ),
            create_listing_index: Arc::from(format!(
                "CREATE INDEX CONCURRENTLY IF NOT EXISTS {runs_list}
                 ON {runs} (agent, (conversation_id COLLATE \"C\"), updated_at DESC, id DESC)
                 INCLUDE (status)
                 WHERE conversation_id IS NOT NULL"
            )),
            drop_listing_index: Arc::from(format!("DROP INDEX CONCURRENTLY IF EXISTS {runs_list}")),
            drop_v3_listing_index: Arc::from(format!(
                "DROP INDEX CONCURRENTLY IF EXISTS {runs_list_v3}"
            )),
            schema_version: Arc::from(format!(
                "SELECT value FROM {meta} WHERE key = 'schema_version'"
            )),
            insert_run: Arc::from(format!(
                "INSERT INTO {runs} (id, agent, conversation_id, parent_id, status, state, wake_at,
                                     sched_at, version, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1, $9, $9)
                 RETURNING {RUN_METADATA_COLUMNS}"
            )),
            load_run: Arc::from(format!(
                "SELECT {} FROM {runs} WHERE id = $1",
                served_columns("")
            )),
            // The observer's read: the same document as `load_run` (the head when it is current,
            // the whole state otherwise), kept as its own statement so a later release can make the
            // observer cheaper than the worker without touching this one. Never a body row.
            load_head: Arc::from(format!(
                "SELECT {} FROM {runs} WHERE id = $1",
                served_columns("")
            )),
            run_header: Arc::from(format!(
                "SELECT {RUN_HEADER_COLUMNS} FROM {runs} WHERE id = $1"
            )),
            load_version: Arc::from(format!("SELECT version FROM {runs} WHERE id = $1")),
            commit_run: Arc::from(format!(
                "UPDATE {runs}
                    SET status = $3, state = $4, wake_at = $5, sched_at = $6,
                        version = version + 1, updated_at = $7
                  WHERE id = $1 AND version = $2
                 RETURNING {RUN_METADATA_COLUMNS}"
            )),
            commit_run_head: Arc::from(format!(
                "UPDATE {runs}
                    SET status = $3, state = $4, wake_at = $5, sched_at = $6,
                        version = version + 1, updated_at = $7, head = $8, head_version = $9
                  WHERE id = $1 AND version = $2
                 RETURNING {RUN_METADATA_COLUMNS}"
            )),
            // The run row is locked for the length of a commit that writes a head, a body or
            // refs: the version check, the foreign-writer check and the CAS are one transaction.
            commit_context: Arc::from(format!(
                "SELECT version, agent, conversation_id, head, head_version
                   FROM {runs} WHERE id = $1 FOR UPDATE"
            )),
            // The rows of one append; `ON CONFLICT DO NOTHING` makes a retry idempotent, and a
            // conflict is resolved by `body_conflicts` inside the same transaction.
            body_insert: Arc::from(format!(
                "INSERT INTO {body} (run_id, generation, idx, message, writer, written_at)
                 SELECT $1, $2, idx, message, $5, $6
                   FROM unnest($3::int[], $4::jsonb[]) AS t(idx, message)
                 ON CONFLICT (run_id, generation, idx) DO NOTHING"
            )),
            body_conflicts: Arc::from(format!(
                "SELECT idx, message, written_at FROM {body}
                  WHERE run_id = $1 AND generation = $2 AND idx >= $3 AND idx < $4
                    AND writer <> $5"
            )),
            body_collect: Arc::from(format!(
                "DELETE FROM {body} WHERE run_id = $1 AND generation = $2 AND idx = ANY($3)
                  AND writer <> $4"
            )),
            body_list: Arc::from(format!(
                "SELECT idx, message FROM {body} WHERE run_id = $1 AND generation = $2
                  ORDER BY idx"
            )),
            gc_body: Arc::from(format!(
                "DELETE FROM {body} WHERE run_id = $1 AND generation <> $2 AND written_at < $3"
            )),
            open_run: Arc::from(format!(
                "SELECT {} FROM {runs}
                  WHERE agent = $1 AND conversation_id = $2 AND status IN ('runnable', 'parked')",
                served_columns("")
            )),
            journal_get: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at FROM {journal} WHERE run_id = $1 AND seq = $2"
            )),
            journal_insert: Arc::from(format!(
                "INSERT INTO {journal} (run_id, seq, name, ok, payload, signature, recorded_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (run_id, seq) DO NOTHING
                 RETURNING seq, name, ok, payload, signature, recorded_at"
            )),
            journal_list: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at FROM {journal} WHERE run_id = $1 ORDER BY seq"
            )),
            claim_due: Arc::from(format!(
                "SELECT {} FROM {p}claim_due($1, $2, $3, $4, $5, $6, $7)",
                served_columns("")
            )),
            renew_lease: Arc::from(format!(
                "UPDATE {runs} SET lease_until = $4
                  WHERE id = $1 AND lease_owner = $2 AND lease_until > $3"
            )),
            release_lease: Arc::from(format!(
                "UPDATE {runs} SET lease_owner = NULL, lease_until = NULL
                  WHERE id = $1 AND lease_owner = $2"
            )),
            lease_until: Arc::from(format!("SELECT lease_until FROM {runs} WHERE id = $1")),
            activity: Arc::from(format!(
                "SELECT count(*) FILTER (WHERE lease_until > $1) AS busy,
                        min(sched_at) FILTER (WHERE lease_until IS NULL OR lease_until <= $1)
                            AS next_due_at
                   FROM {runs} WHERE sched_at IS NOT NULL AND agent = ANY($2)"
            )),
            // Batched so a large backlog never becomes one huge transaction.
            // SKIP LOCKED lets concurrent sweepers share the work.
            purge: Arc::from(format!(
                "DELETE FROM {runs}
                  WHERE id IN (
                    SELECT id FROM {runs}
                     WHERE agent = $1 AND status IN ('done', 'failed') AND updated_at < $2
                     LIMIT $3
                     FOR UPDATE SKIP LOCKED
                  )"
            )),
            list_prefix: Arc::from(list_sql(&runs, Scope::Prefix)),
            list_exact: Arc::from(list_sql(&runs, Scope::Exact)),
            count_prefix: Arc::from(count_sql(&runs, Scope::Prefix)),
            count_exact: Arc::from(count_sql(&runs, Scope::Exact)),
            push_put: Arc::from(format!(
                "INSERT INTO {push} (run_id, id, agent, owner, config, cursor, state, attempts,
                                    last_error, next_attempt_at, version, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, 'active', 0, NULL, $7, 1, $7, $7)
                 ON CONFLICT (run_id, id) DO UPDATE
                    SET agent = EXCLUDED.agent, owner = EXCLUDED.owner, config = EXCLUDED.config,
                        cursor = EXCLUDED.cursor, state = 'active', attempts = 0, last_error = NULL,
                        next_attempt_at = EXCLUDED.next_attempt_at, lease_owner = NULL,
                        lease_until = NULL, version = {push}.version + 1,
                        updated_at = EXCLUDED.updated_at
                 RETURNING {PUSH_COLUMNS}"
            )),
            push_list: Arc::from(format!(
                "SELECT {PUSH_COLUMNS} FROM {push} WHERE run_id = $1 ORDER BY id"
            )),
            push_delete: Arc::from(format!("DELETE FROM {push} WHERE run_id = $1 AND id = $2")),
            push_claim: Arc::from(format!(
                "WITH due AS (
                    SELECT run_id, id FROM {push}
                     WHERE agent = ANY($1) AND state = 'active' AND next_attempt_at <= $2
                       AND (lease_until IS NULL OR lease_until <= $2)
                     ORDER BY next_attempt_at, run_id, id
                     LIMIT $3
                     FOR UPDATE SKIP LOCKED
                 )
                 UPDATE {push} p SET lease_owner = $4, lease_until = $5
                   FROM due
                  WHERE p.run_id = due.run_id AND p.id = due.id
                 RETURNING p.run_id, p.id, p.agent, p.owner, p.config, p.cursor, p.state,
                           p.attempts, p.last_error, p.next_attempt_at, p.version, p.created_at,
                           p.updated_at"
            )),
            push_commit: Arc::from(format!(
                "UPDATE {push}
                    SET state = $4, cursor = $5, attempts = $6, last_error = $7,
                        next_attempt_at = $8, version = version + 1, updated_at = $9,
                        lease_owner = NULL, lease_until = NULL
                  WHERE run_id = $1 AND id = $2 AND version = $3
                 RETURNING {PUSH_COLUMNS}"
            )),
            push_version: Arc::from(format!(
                "SELECT version FROM {push} WHERE run_id = $1 AND id = $2"
            )),
            put_blob: Arc::from(format!(
                "INSERT INTO {blob} (digest, bytes, size, created_at)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (digest) DO NOTHING"
            )),
            get_blob: Arc::from(format!("SELECT bytes FROM {blob} WHERE digest = $1")),
            blob_exists: Arc::from(format!(
                "SELECT EXISTS(SELECT 1 FROM {blob} WHERE digest = $1)"
            )),
            // The refs of one commit. `ON CONFLICT DO NOTHING` makes a retried commit (or two
            // artifacts with the same bytes) one no-op per digest already referenced.
            commit_blobs: Arc::from(format!(
                "INSERT INTO {run_blob} (run_id, digest)
                 SELECT $1, digest FROM unnest($2::text[]) AS digest
                 ON CONFLICT (run_id, digest) DO NOTHING"
            )),
            // Unreferenced blobs older than the cutoff, in batches so a backlog never becomes one
            // huge transaction. `NOT EXISTS` on the digest index is the whole question.
            purge_blobs: Arc::from(format!(
                "DELETE FROM {blob}
                  WHERE digest IN (
                    SELECT b.digest FROM {blob} b
                     WHERE b.created_at < $1
                       AND NOT EXISTS (SELECT 1 FROM {run_blob} r WHERE r.digest = b.digest)
                     LIMIT $2
                  )"
            )),
            runs_pkey,
            open_conversation_index,
        }
    }
}

/// The claim function (schema version 9, ADR 0082 slice P2): `<prefix>claim_due(agents, worker,
/// pinned, busy, now, until, max)`. It picks the runs of `agents` that are due (`sched_at <= now`),
/// not in `busy` (the runs the caller is stepping) and whose lease is free or ended, in claim order
/// (`sched_at`, `id`), at most `max`, locks them with `FOR UPDATE SKIP LOCKED` so a claim never
/// waits for a row another worker holds, sets the lease (`lease_owner = worker`,
/// `lease_until = until`) and returns the claimed runs in that order, each as the record a reader
/// is served (the `served` column). With `pinned`, only a run no worker owns or the worker owns is
/// a candidate, and the claim ties it to the worker (`COALESCE` keeps an existing owner); without
/// it the owner is neither read nor written.
///
/// Both times are arguments (decision 2): the database's clock is never read. A SQL-standard body
/// (`BEGIN ATOMIC`) is parsed and bound when the function is created, so a renamed column fails
/// the migration, not a claim. The one statement is a data-modifying `WITH` whose rows are then
/// ordered: the order of an `UPDATE .. RETURNING` is unspecified.
fn claim_due_function(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}claim_due(
             in_agents text[], in_worker text, in_pinned boolean, in_busy uuid[],
             in_now timestamptz, in_until timestamptz, in_limit bigint)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text,
                        served jsonb, wake_at timestamptz, version bigint,
                        created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql
         BEGIN ATOMIC
             WITH due AS (
                 SELECT d.id FROM {runs} d
                  WHERE d.agent = ANY(in_agents)
                    AND d.id <> ALL(in_busy)
                    AND d.sched_at <= in_now
                    AND (d.lease_until IS NULL OR d.lease_until <= in_now)
                    AND (NOT in_pinned OR d.owner IS NULL OR d.owner = in_worker)
                  ORDER BY d.sched_at, d.id
                  LIMIT in_limit
                  FOR UPDATE SKIP LOCKED
             ), claimed AS (
                 UPDATE {runs} r
                    SET lease_owner = in_worker, lease_until = in_until,
                        owner = CASE WHEN in_pinned THEN COALESCE(r.owner, in_worker) ELSE r.owner END
                   FROM due
                  WHERE r.id = due.id
                 RETURNING r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served,
                           r.wake_at, r.version, r.created_at, r.updated_at, r.sched_at
             )
             SELECT c.id, c.agent, c.conversation_id, c.parent_id, c.status, c.served,
                    c.wake_at, c.version, c.created_at, c.updated_at
               FROM claimed c
              ORDER BY c.sched_at, c.id;
         END"
    )
}

#[derive(Clone, Copy)]
enum Scope {
    Prefix,
    Exact,
}

/// The listing statement. `$1` agent, `$2` statuses (or `NULL`), `$3` updated since (or `NULL`),
/// `$4` and `$5` the position to continue after (or `NULL`), `$6` the limit, `$7` the scope (the
/// prefix, or the conversation) and `$8` the first text above every text that starts with the
/// prefix (`NULL` for an exact scope). The prefix is a range over the index **and** an exact
/// `starts_with`, so the range may be wide but never wrong.
fn list_sql(runs: &str, scope: Scope) -> String {
    let columns = served_columns("");
    format!(
        "SELECT {columns} FROM {runs}
          WHERE agent = $1
            AND {}
            AND ($2::text[] IS NULL OR status = ANY($2))
            AND ($3::timestamptz IS NULL OR updated_at >= $3)
            AND ($4::timestamptz IS NULL OR (updated_at, id) < ($4, $5::uuid))
          ORDER BY updated_at DESC, id DESC
          LIMIT $6",
        scope_sql(scope, "$7", "$8")
    )
}

/// The counting statement: `$1` agent, `$2` statuses, `$3` updated since, `$4` the scope, `$5` the
/// bound of a prefix (as in [`list_sql`], without the position and the limit).
fn count_sql(runs: &str, scope: Scope) -> String {
    format!(
        "SELECT count(*) FROM {runs}
          WHERE agent = $1
            AND {}
            AND ($2::text[] IS NULL OR status = ANY($2))
            AND ($3::timestamptz IS NULL OR updated_at >= $3)",
        scope_sql(scope, "$4", "$5")
    )
}

fn scope_sql(scope: Scope, text: &str, bound: &str) -> String {
    match scope {
        Scope::Prefix => format!(
            "conversation_id COLLATE \"C\" >= {text} AND conversation_id COLLATE \"C\" < {bound}
             AND starts_with(conversation_id, {text})"
        ),
        Scope::Exact => format!("conversation_id COLLATE \"C\" = {text} AND {bound}::text IS NULL"),
    }
}

/// The first text above every text that starts with `prefix` in the "C" collation (byte order):
/// the prefix and the highest code point. Any text with the prefix is below it, and the
/// `starts_with` of the statement makes the bound's looseness harmless.
fn prefix_end(prefix: &str) -> String {
    let mut end = prefix.to_owned();
    end.push(char::MAX);
    end
}

fn to_i64(n: u64, what: &str) -> StoreResult<i64> {
    i64::try_from(n).map_err(|_| StoreError::InvalidInput(format!("{what} {n} exceeds i64::MAX")))
}

/// A [`Timestamp`] as the driver binds it: `postgres-types`' `with-jiff-0_2` maps
/// `jiff::Timestamp` to `TIMESTAMPTZ` (microseconds since 2000, the bytes chrono wrote), so the
/// store converts at the edge instead of carrying a bridge type of its own.
fn sql_time(t: Timestamp) -> jiff::Timestamp {
    t.0
}

/// How a commit that wrote a head, a body or refs ended, before its error is mapped (a driver
/// error needs the connection back before it can be looked up).
enum CommitOutcome {
    Written(Row, Option<BodyPlan>),
    Missing,
    Conflict(u64),
    Rejected(tokio_postgres::Error),
}

/// The rows one commit writes and where they go, resolved inside its transaction.
struct BodyPlan {
    generation: Uuid,
    start: usize,
    writer: Uuid,
    rows: Vec<BodyRow>,
    written_at: Timestamp,
}

/// Resolve the generation and the rows a commit writes, and patch the head it carries.
fn plan_body(
    head: &mut Option<Value>,
    current_head: Option<&Value>,
    head_version: Option<i64>,
    expected: i64,
    body: BodyWrite,
    written_at: Timestamp,
) -> StoreResult<BodyPlan> {
    let BodyWrite {
        generation,
        rows,
        writer,
    } = body;
    // The rows are a transcript: index `i` is the message at `i`. A wrong index would write the
    // wrong offset while the head's `len` still matched.
    for (position, row) in rows.iter().enumerate() {
        let position = u32::try_from(position)
            .map_err(|_| StoreError::InvalidInput("a transcript is longer than u32".into()))?;
        if row.idx != position {
            return Err(StoreError::InvalidInput(format!(
                "body row {position} has index {}",
                row.idx
            )));
        }
    }
    let current = if head_version == Some(expected) {
        current_head.and_then(head_body)
    } else {
        None
    };
    let target = generation
        .or(current.map(|(generation, _)| generation))
        .unwrap_or_else(Uuid::new_v4);
    // A new generation writes the whole transcript; an append writes only the rows after the
    // head's `len`. The runtime guarantees the rows start with the old transcript.
    let start = match (generation, current) {
        (Some(_), _) | (None, None) => 0,
        (None, Some((_, len))) => usize::try_from(len)
            .map_err(|_| StoreError::InvalidInput("body length exceeds usize".into()))?,
    };
    if start > rows.len() {
        return Err(StoreError::InvalidInput(format!(
            "the body append starts at {start}, past the {} rows given",
            rows.len()
        )));
    }
    let len = u32::try_from(rows.len())
        .map_err(|_| StoreError::InvalidInput("a transcript is longer than u32".into()))?;
    if let Some(head) = head.as_mut() {
        set_head_body(head, target, len)?;
    }
    Ok(BodyPlan {
        generation: target,
        start,
        writer,
        rows,
        written_at,
    })
}

/// The generation and length a v5 head names, if it names one.
fn head_body(head: &Value) -> Option<(Uuid, u64)> {
    let body = head.get("body")?;
    let generation = body.get("generation")?.as_str()?.parse().ok()?;
    let len = body.get("len")?.as_u64()?;
    Some((generation, len))
}

/// Patch a v5 head's `body` to the generation and length its commit writes.
fn set_head_body(head: &mut Value, generation: Uuid, len: u32) -> StoreResult<()> {
    let body = head
        .get_mut("body")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| StoreError::InvalidInput("a v5 head must carry a body object".into()))?;
    body.insert(
        "generation".to_owned(),
        Value::String(generation.to_string()),
    );
    body.insert("len".to_owned(), Value::from(len));
    Ok(())
}

/// One column of a row, by name. A failure here is stored data that breaks an invariant (or a
/// schema the store does not expect): `Corrupt`, never retried for ever.
fn decode<'a, T: FromSql<'a>>(row: &'a Row, column: &str) -> StoreResult<T> {
    row.try_get(column).map_err(corrupt_source)
}

/// One column of a row, by position (an expression without a name).
fn decode_at<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> StoreResult<T> {
    row.try_get(index).map_err(corrupt_source)
}

fn corrupt_source(err: tokio_postgres::Error) -> StoreError {
    StoreError::Backend {
        class: ErrorClass::Corrupt,
        source: Box::new(err),
    }
}

/// A row of [`served_columns`]: the record with the document a reader is served as its `state`.
fn run_from_row(row: &Row) -> StoreResult<RunRecord> {
    let mut run = run_metadata_from_row(row)?;
    run.state = decode(row, "served")?;
    Ok(run)
}

/// A row of [`RUN_HEADER_COLUMNS`]: the record's metadata and its lease, never `state`.
fn run_header_from_row(row: &Row) -> StoreResult<RunHeader> {
    let status: String = decode(row, "status")?;
    let version: i64 = decode(row, "version")?;
    Ok(RunHeader {
        id: RunId(decode(row, "id")?),
        agent: decode(row, "agent")?,
        conversation_id: decode(row, "conversation_id")?,
        parent_id: decode::<Option<Uuid>>(row, "parent_id")?.map(RunId),
        status: RunStatus::parse(&status)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown run status {status:?}")))?,
        wake_at: opt_time(row, "wake_at")?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("negative version {version}")))?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
        lease_until: opt_time(row, "lease_until")?,
    })
}

/// A row of [`RUN_METADATA_COLUMNS`]: the record a write returns, whose `state` is
/// [`Value::Null`].
fn run_metadata_from_row(row: &Row) -> StoreResult<RunRecord> {
    let status: String = decode(row, "status")?;
    let version: i64 = decode(row, "version")?;
    Ok(RunRecord {
        id: RunId(decode(row, "id")?),
        agent: decode(row, "agent")?,
        conversation_id: decode(row, "conversation_id")?,
        parent_id: decode::<Option<Uuid>>(row, "parent_id")?.map(RunId),
        status: RunStatus::parse(&status)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown run status {status:?}")))?,
        state: Value::Null,
        wake_at: opt_time(row, "wake_at")?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("negative version {version}")))?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

fn time(row: &Row, column: &str) -> StoreResult<Timestamp> {
    decode::<jiff::Timestamp>(row, column).map(Timestamp)
}

fn opt_time(row: &Row, column: &str) -> StoreResult<Option<Timestamp>> {
    decode::<Option<jiff::Timestamp>>(row, column).map(|at| at.map(Timestamp))
}

fn push_from_row(row: &Row) -> StoreResult<PushRecord> {
    let state: String = decode(row, "state")?;
    let version: i64 = decode(row, "version")?;
    let attempts: i32 = decode(row, "attempts")?;
    Ok(PushRecord {
        run: RunId(decode(row, "run_id")?),
        id: decode(row, "id")?,
        agent: decode(row, "agent")?,
        owner: decode(row, "owner")?,
        config: decode(row, "config")?,
        cursor: decode(row, "cursor")?,
        state: PushState::parse(&state)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown push state {state:?}")))?,
        attempts: u32::try_from(attempts)
            .map_err(|_| StoreError::Corrupt(format!("negative attempts {attempts}")))?,
        last_error: decode(row, "last_error")?,
        next_attempt_at: time(row, "next_attempt_at")?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("negative version {version}")))?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

fn entry_from_row(row: &Row) -> StoreResult<JournalEntry> {
    let seq: i64 = decode(row, "seq")?;
    Ok(JournalEntry {
        seq: u64::try_from(seq).map_err(|_| StoreError::Corrupt(format!("negative seq {seq}")))?,
        name: decode(row, "name")?,
        ok: decode(row, "ok")?,
        payload: decode(row, "payload")?,
        recorded_at: time(row, "recorded_at")?,
        signature: decode(row, "signature")?,
    })
}

/// The server's `server_version_num` (for example `180007` for 18.7).
async fn server_version_num(client: &ClientWrapper) -> StoreResult<i32> {
    let stmt = client
        .prepare_cached("SELECT current_setting('server_version_num')::integer")
        .await
        .map_err(classify)?;
    client
        .query_one(&stmt, &[])
        .await
        .map_err(classify)
        .and_then(|row| decode_at(&row, 0))
}

/// Refuse a server older than `floor` (a `server_version_num`): [`StoreError::InvalidInput`], so a
/// binary exits 78 and a supervisor does not restart it into the same refusal.
fn check_server_version(num: i32, floor: i32) -> StoreResult<()> {
    if num >= floor {
        return Ok(());
    }
    Err(StoreError::InvalidInput(format!(
        "PostgreSQL {}.{} is older than {}, the oldest server adam-store-postgres supports (ADR \
         0082): upgrade the server before this release; nothing was changed",
        num / 10_000,
        num % 10_000,
        floor / 10_000,
    )))
}

impl PgStore {
    /// [`Store::migrate`] against a floor of the caller's: the tests raise it above the server's
    /// own version to see a refusal on the one server CI runs.
    async fn migrate_with_floor(&self, floor: i32) -> StoreResult<()> {
        // One connection for the whole migration: the listing-index upgrade must run outside a
        // transaction, so the migration takes a session-level advisory lock on this connection and
        // opens its transaction on it too. The transaction's own `pg_advisory_xact_lock` is
        // re-entrant for this session and still excludes a migrator of an older release, which
        // takes only that lock.
        // On the database itself (`directUrl`) when there is one: a transaction-mode pooler would
        // hand the next statement to another server connection, and the session lock with it.
        let object = match &self.direct {
            Some(direct) => {
                let one = direct.pool(1)?;
                one.get().await.map_err(classify_pool)?
            }
            None => self.pool.get().await.map_err(classify_pool)?,
        };
        // A session lock lives as long as its connection. Take the connection out of the pool
        // rather than returning it, so an error or a panic cannot leave the lock held on a
        // connection another task would reuse; dropping it closes the connection and releases the
        // lock.
        let mut client = Object::take(object);
        // The floor first: an older server is refused before any lock is taken or DDL sent.
        check_server_version(server_version_num(&client).await?, floor)?;
        // A migration may legitimately run past the configured statement timeout (a concurrent index
        // build): it is exempt, on this connection only, which is closed when it ends.
        client
            .batch_execute("SET statement_timeout = 0")
            .await
            .map_err(classify)?;
        let stmt = client
            .prepare_cached("SELECT pg_advisory_lock(hashtext($1))")
            .await
            .map_err(classify)?;
        client
            .execute(&stmt, &[&self.sql.migrate_lock])
            .await
            .map_err(classify)?;
        self.migrate_locked(&mut client).await
    }
}

#[async_trait]
impl Store for PgStore {
    /// Create or upgrade the schema. Refuses a server older than PostgreSQL 18
    /// ([`MIN_SERVER_VERSION_NUM`]) with [`StoreError::InvalidInput`] before any lock or DDL.
    async fn migrate(&self) -> StoreResult<()> {
        self.migrate_with_floor(MIN_SERVER_VERSION_NUM).await
    }

    async fn create_run(&self, new: NewRun) -> StoreResult<RunRecord> {
        let t = now();
        let wake_at = new.wake_at.map(truncate_ms);
        let parent = new.parent_id.map(|p| p.0);
        let sched = sched_at(new.status, wake_at, t);
        let (t, wake_at, sched) = (sql_time(t), wake_at.map(sql_time), sched.map(sql_time));
        let status = new.status.as_str();
        let state = storable(&new.state);
        let params: &[&(dyn ToSql + Sync)] = &[
            &new.id.0,
            &new.agent,
            &new.conversation_id,
            &parent,
            &status,
            state.as_ref(),
            &wake_at,
            &sched,
            &t,
        ];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.insert_run)
            .await
            .map_err(classify)?;
        let row = client.query_one(&stmt, params).await.map_err(|e| {
            self.map_write_err(e, new.id, &new.agent, new.conversation_id.as_deref())
        })?;
        run_metadata_from_row(&row)
    }

    async fn load_run(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.load_run)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .as_ref()
            .map(run_from_row)
            .transpose()
    }

    async fn load_head(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        // One statement: the head when it is current, the whole state otherwise. Never a body
        // row, which is the read win of the v5 view.
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.load_head)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .as_ref()
            .map(run_from_row)
            .transpose()
    }

    async fn run_header(&self, id: RunId) -> StoreResult<Option<RunHeader>> {
        // One statement over the primary key: the header columns and the lease, never `state`.
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.run_header)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .as_ref()
            .map(run_header_from_row)
            .transpose()
    }

    async fn commit_run(
        &self,
        id: RunId,
        expected: u64,
        update: RunUpdate,
    ) -> StoreResult<RunRecord> {
        let t = now();
        let expected = to_i64(expected, "version")?;
        let RunUpdate {
            status,
            state,
            head,
            body,
            blobs,
            wake_at,
        } = update;
        let wake_at = wake_at.map(truncate_ms);
        let sched = sched_at(status, wake_at, t);
        let (t_sql, wake_at_sql, sched_sql) =
            (sql_time(t), wake_at.map(sql_time), sched.map(sql_time));
        let status_sql = status.as_str();
        let state_sql = storable(&state);
        let params: &[&(dyn ToSql + Sync)] = &[
            &id.0,
            &expected,
            &status_sql,
            state_sql.as_ref(),
            &wake_at_sql,
            &sched_sql,
            &t_sql,
        ];
        // A commit that writes no head, no body row and no reference is the single statement it
        // always was: the headless commit (a delivery, a cancel, a park) pays no BEGIN.
        if head.is_none() && body.is_none() && blobs.is_empty() {
            // The connection is given back before a helper that needs another one runs: a pool
            // whose every connection is held by a commit waiting for a second one deadlocks.
            let result = {
                let mut client = self.conn().await?;
                let stmt = client
                    .prepare_cached(&self.sql.commit_run)
                    .await
                    .map_err(classify)?;
                client.query_opt(&stmt, params).await
            };
            return match result {
                Ok(row) => self.finish_commit(row, id, expected as u64).await,
                Err(err) => Err(self.commit_error(err, id).await?),
            };
        }
        self.commit_parts(id, expected, params, head, body, &blobs, t)
            .await
    }

    async fn open_run_for_conversation(
        &self,
        agent: &str,
        conversation_id: &str,
    ) -> StoreResult<Option<RunRecord>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.open_run)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&agent, &conversation_id])
            .await
            .map_err(classify)?
            .as_ref()
            .map(run_from_row)
            .transpose()
    }

    async fn journal_get(&self, run: RunId, seq: u64) -> StoreResult<Option<JournalEntry>> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(None);
        };
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.journal_get)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&run.0, &seq])
            .await
            .map_err(classify)?
            .as_ref()
            .map(entry_from_row)
            .transpose()
    }

    async fn journal_put(&self, run: RunId, entry: JournalEntry) -> StoreResult<JournalEntry> {
        let seq = to_i64(entry.seq, "journal seq")?;
        let payload = storable(&entry.payload);
        let recorded_at = sql_time(truncate_ms(entry.recorded_at));
        let params: &[&(dyn ToSql + Sync)] = &[
            &run.0,
            &seq,
            &entry.name,
            &entry.ok,
            payload.as_ref(),
            &entry.signature,
            &recorded_at,
        ];
        // The connection is given back before `journal_get`, which needs one of its own.
        let inserted = {
            let mut client = self.conn().await?;
            let stmt = client
                .prepare_cached(&self.sql.journal_insert)
                .await
                .map_err(classify)?;
            client
                .query_opt(&stmt, params)
                .await
                .map_err(|e| self.map_write_err(e, run, "", None))
        }?;
        if let Some(row) = inserted {
            return entry_from_row(&row);
        }
        // Someone else recorded this step first: theirs is the truth.
        let existing = self.journal_get(run, entry.seq).await?.ok_or_else(|| {
            StoreError::Corrupt(format!("journal entry {run}/{} vanished", entry.seq))
        })?;
        if existing.name != entry.name {
            return Err(StoreError::NonDeterminism {
                run,
                seq: entry.seq,
                recorded: existing.name,
                requested: entry.name,
            });
        }
        Ok(existing)
    }

    async fn journal_list(&self, run: RunId) -> StoreResult<Vec<JournalEntry>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.journal_list)
            .await
            .map_err(classify)?;
        let rows = client.query(&stmt, &[&run.0]).await.map_err(classify)?;
        rows.iter().map(entry_from_row).collect()
    }

    async fn claim_due(
        &self,
        agents: &[String],
        worker: &str,
        scope: ClaimScope,
        busy: &[RunId],
        now: Timestamp,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<Lease>> {
        if agents.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let now = truncate_ms(now);
        let until = add_ttl(now, ttl);
        let pinned = match scope {
            ClaimScope::Any => false,
            ClaimScope::Pinned => true,
        };
        let busy: Vec<Uuid> = busy.iter().map(|id| id.0).collect();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let (now_sql, until_sql) = (sql_time(now), sql_time(until));
        let params: &[&(dyn ToSql + Sync)] = &[
            &agents, &worker, &pinned, &busy, &now_sql, &until_sql, &limit,
        ];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.claim_due)
            .await
            .map_err(classify)?;
        let rows = client.query(&stmt, params).await.map_err(classify)?;
        // The function returns the runs in claim order (`sched_at`, `id`).
        rows.iter()
            .map(|row| {
                Ok(Lease {
                    run: run_from_row(row)?,
                    worker: worker.to_owned(),
                    until,
                })
            })
            .collect()
    }

    async fn renew_lease(
        &self,
        id: RunId,
        worker: &str,
        now: Timestamp,
        ttl: Duration,
    ) -> StoreResult<bool> {
        let now = truncate_ms(now);
        let until = add_ttl(now, ttl);
        let (now_sql, until_sql) = (sql_time(now), sql_time(until));
        let params: &[&(dyn ToSql + Sync)] = &[&id.0, &worker, &now_sql, &until_sql];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.renew_lease)
            .await
            .map_err(classify)?;
        let done = client.execute(&stmt, params).await.map_err(classify)?;
        Ok(done == 1)
    }

    async fn release_lease(&self, id: RunId, worker: &str) -> StoreResult<()> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.release_lease)
            .await
            .map_err(classify)?;
        client
            .execute(&stmt, &[&id.0, &worker])
            .await
            .map_err(classify)?;
        Ok(())
    }

    async fn lease_until(&self, id: RunId) -> StoreResult<Option<Timestamp>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.lease_until)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .as_ref()
            .map(|row| opt_time(row, "lease_until"))
            .transpose()
            .map(Option::flatten)
    }

    async fn activity(&self, agents: &[String], now: Timestamp) -> StoreResult<StoreActivity> {
        let at = sql_time(truncate_ms(now));
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.activity)
            .await
            .map_err(classify)?;
        let row = client
            .query_one(&stmt, &[&at, &agents])
            .await
            .map_err(classify)?;
        let busy: i64 = decode_at(&row, 0)?;
        Ok(StoreActivity {
            busy: u64::try_from(busy)
                .map_err(|_| StoreError::Corrupt(format!("negative count {busy}")))?,
            next_due_at: opt_time(&row, "next_due_at")?,
            // ANR-1575 groups the open runs by epoch here; until then the answer says unknown.
            open_runs: None,
        })
    }

    async fn list_runs(&self, query: &RunQuery) -> StoreResult<Vec<RunRecord>> {
        let (statement, scope, upper) = match &query.scope {
            ConversationScope::Prefix(p) => (&self.sql.list_prefix, p.clone(), Some(prefix_end(p))),
            ConversationScope::Exact(e) => (&self.sql.list_exact, e.clone(), None),
        };
        let statuses: Option<Vec<String>> = query
            .statuses
            .as_ref()
            .map(|s| s.iter().map(|s| s.as_str().to_owned()).collect());
        let updated_since = query.updated_since.map(truncate_ms).map(sql_time);
        let after = query.after.map(|(at, _)| sql_time(truncate_ms(at)));
        let after_id = query.after.map(|(_, id)| id.0);
        let limit = i64::try_from(query.limit).unwrap_or(i64::MAX);
        let params: &[&(dyn ToSql + Sync)] = &[
            &query.agent,
            &statuses,
            &updated_since,
            &after,
            &after_id,
            &limit,
            &scope,
            &upper,
        ];
        let mut client = self.conn().await?;
        let stmt = client.prepare_cached(statement).await.map_err(classify)?;
        let rows = client.query(&stmt, params).await.map_err(classify)?;
        rows.iter().map(run_from_row).collect()
    }

    async fn count_runs(&self, query: &RunQuery) -> StoreResult<u64> {
        let (statement, scope, upper) = match &query.scope {
            ConversationScope::Prefix(p) => {
                (&self.sql.count_prefix, p.clone(), Some(prefix_end(p)))
            }
            ConversationScope::Exact(e) => (&self.sql.count_exact, e.clone(), None),
        };
        let statuses: Option<Vec<String>> = query
            .statuses
            .as_ref()
            .map(|s| s.iter().map(|s| s.as_str().to_owned()).collect());
        let updated_since = query.updated_since.map(truncate_ms).map(sql_time);
        let params: &[&(dyn ToSql + Sync)] =
            &[&query.agent, &statuses, &updated_since, &scope, &upper];
        let mut client = self.conn().await?;
        let stmt = client.prepare_cached(statement).await.map_err(classify)?;
        let row = client.query_one(&stmt, params).await.map_err(classify)?;
        let count: i64 = decode_at(&row, 0)?;
        u64::try_from(count).map_err(|_| StoreError::Corrupt(format!("negative count {count}")))
    }

    async fn push_put(&self, new: NewPushConfig) -> StoreResult<PushRecord> {
        let config = storable(&new.config);
        let cursor = storable(&new.cursor);
        let created = sql_time(now());
        let params: &[&(dyn ToSql + Sync)] = &[
            &new.run.0,
            &new.id,
            &new.agent,
            &new.owner,
            config.as_ref(),
            cursor.as_ref(),
            &created,
        ];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.push_put)
            .await
            .map_err(classify)?;
        let row = client
            .query_one(&stmt, params)
            .await
            .map_err(|e| self.map_write_err(e, new.run, &new.agent, None))?;
        push_from_row(&row)
    }

    async fn push_list(&self, run: RunId) -> StoreResult<Vec<PushRecord>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.push_list)
            .await
            .map_err(classify)?;
        let rows = client.query(&stmt, &[&run.0]).await.map_err(classify)?;
        rows.iter().map(push_from_row).collect()
    }

    async fn push_delete(&self, run: RunId, id: &str) -> StoreResult<bool> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.push_delete)
            .await
            .map_err(classify)?;
        let done = client
            .execute(&stmt, &[&run.0, &id])
            .await
            .map_err(classify)?;
        Ok(done == 1)
    }

    async fn push_claim_due(
        &self,
        agents: &[String],
        worker: &str,
        now: Timestamp,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<PushRecord>> {
        if agents.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let now = truncate_ms(now);
        let until = add_ttl(now, ttl);
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let (now_sql, until_sql) = (sql_time(now), sql_time(until));
        let params: &[&(dyn ToSql + Sync)] = &[&agents, &now_sql, &limit, &worker, &until_sql];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.push_claim)
            .await
            .map_err(classify)?;
        let rows = client.query(&stmt, params).await.map_err(classify)?;
        // RETURNING order is unspecified; restore the claim order.
        let mut claimed = rows
            .iter()
            .map(push_from_row)
            .collect::<StoreResult<Vec<_>>>()?;
        claimed.sort_by(|a, b| {
            (a.next_attempt_at, a.run, &a.id).cmp(&(b.next_attempt_at, b.run, &b.id))
        });
        Ok(claimed)
    }

    async fn push_commit(
        &self,
        run: RunId,
        id: &str,
        expected: u64,
        progress: PushProgress,
    ) -> StoreResult<PushRecord> {
        let attempts = i32::try_from(progress.attempts).map_err(|_| {
            StoreError::InvalidInput(format!("attempts {} exceeds i32::MAX", progress.attempts))
        })?;
        let cursor = storable(&progress.cursor);
        let expected = to_i64(expected, "version")?;
        let state = progress.state.as_str();
        let next_attempt_at = sql_time(truncate_ms(progress.next_attempt_at));
        let updated = sql_time(now());
        let params: &[&(dyn ToSql + Sync)] = &[
            &run.0,
            &id,
            &expected,
            &state,
            cursor.as_ref(),
            &attempts,
            &progress.last_error,
            &next_attempt_at,
            &updated,
        ];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.push_commit)
            .await
            .map_err(classify)?;
        let row = client
            .query_opt(&stmt, params)
            .await
            .map_err(|e| self.map_write_err(e, run, "", None))?;
        if let Some(row) = row {
            return push_from_row(&row);
        }
        let stmt = client
            .prepare_cached(&self.sql.push_version)
            .await
            .map_err(classify)?;
        let actual: Option<i64> = client
            .query_opt(&stmt, &[&run.0, &id])
            .await
            .map_err(classify)?
            .map(|row| decode_at(&row, 0))
            .transpose()?;
        match actual {
            None => Err(StoreError::NotFound(run)),
            Some(actual) => Err(StoreError::Conflict {
                run,
                expected: expected as u64,
                actual: actual as u64,
            }),
        }
    }

    async fn purge_finished(&self, agent: &str, before: Timestamp) -> StoreResult<u64> {
        let mut total = 0;
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.purge)
            .await
            .map_err(classify)?;
        let before_sql = sql_time(before);
        loop {
            let done = client
                .execute(&stmt, &[&agent, &before_sql, &PURGE_BATCH])
                .await
                .map_err(classify)?;
            total += done;
            if done < PURGE_BATCH as u64 {
                break;
            }
        }
        // The run's refs cascaded with it; a digest no surviving run references and that was
        // written before the cutoff goes in the same sweep.
        self.sweep_blobs(&mut client, before).await?;
        Ok(total)
    }

    fn keeps_bodies(&self) -> bool {
        true
    }

    async fn body_list(&self, run: RunId, generation: Uuid) -> StoreResult<Vec<BodyRow>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.body_list)
            .await
            .map_err(classify)?;
        let rows = client
            .query(&stmt, &[&run.0, &generation])
            .await
            .map_err(classify)?;
        rows.iter()
            .map(|row| {
                let idx: i32 = decode_at(row, 0)?;
                Ok(BodyRow {
                    idx: u32::try_from(idx)
                        .map_err(|_| StoreError::Corrupt(format!("negative body index {idx}")))?,
                    message: decode_at(row, 1)?,
                })
            })
            .collect()
    }

    async fn gc_body(
        &self,
        run: RunId,
        keep_generation: Uuid,
        before: Timestamp,
    ) -> StoreResult<u64> {
        let before = sql_time(before);
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.gc_body)
            .await
            .map_err(classify)?;
        client
            .execute(&stmt, &[&run.0, &keep_generation, &before])
            .await
            .map_err(classify)
    }

    fn keeps_blobs(&self) -> bool {
        true
    }

    async fn put_blob(&self, id: &BlobId, bytes: &[u8]) -> StoreResult<()> {
        // Idempotent: `ON CONFLICT DO NOTHING` keeps the first bytes of a digest, and the CHECK on
        // `size` refuses a row whose two columns disagree.
        let size = to_i64(bytes.len() as u64, "blob size")?;
        let created = sql_time(now());
        let params: &[&(dyn ToSql + Sync)] = &[&id.as_str(), &bytes, &size, &created];
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.put_blob)
            .await
            .map_err(classify)?;
        client.execute(&stmt, params).await.map_err(classify)?;
        Ok(())
    }

    async fn blob_stored(&self, id: &BlobId) -> StoreResult<bool> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.blob_exists)
            .await
            .map_err(classify)?;
        let row = client
            .query_one(&stmt, &[&id.as_str()])
            .await
            .map_err(classify)?;
        decode(&row, "exists")
    }

    async fn get_blob(&self, id: &BlobId) -> StoreResult<Option<Vec<u8>>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.get_blob)
            .await
            .map_err(classify)?;
        client
            .query_opt(&stmt, &[&id.as_str()])
            .await
            .map_err(classify)?
            .as_ref()
            .map(|row| decode(row, "bytes"))
            .transpose()
    }

    async fn purge_blobs(&self, before: Timestamp) -> StoreResult<u64> {
        let mut client = self.conn().await?;
        self.sweep_blobs(&mut client, before).await
    }
}

impl PgStore {
    /// Delete unreferenced blobs older than `before` in batches; returns how many.
    async fn sweep_blobs(&self, client: &mut Conn, before: Timestamp) -> StoreResult<u64> {
        let stmt = client
            .prepare_cached(&self.sql.purge_blobs)
            .await
            .map_err(classify)?;
        let before = sql_time(before);
        let mut total = 0;
        loop {
            let done = client
                .execute(&stmt, &[&before, &PURGE_BATCH])
                .await
                .map_err(classify)?;
            total += done;
            if done < PURGE_BATCH as u64 {
                return Ok(total);
            }
        }
    }

    /// The row a failed commit writes no version for: the version moved, or the run is gone.
    async fn commit_conflict(&self, id: RunId, expected: u64) -> StoreResult<RunRecord> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.load_version)
            .await
            .map_err(classify)?;
        let actual: Option<i64> = client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .map(|row| decode_at(&row, 0))
            .transpose()?;
        match actual {
            None => Err(StoreError::NotFound(id)),
            Some(actual) => Err(StoreError::Conflict {
                run: id,
                expected,
                actual: actual as u64,
            }),
        }
    }

    /// The row a winning commit returned, or the version conflict it did not.
    async fn finish_commit(
        &self,
        row: Option<Row>,
        id: RunId,
        expected: u64,
    ) -> StoreResult<RunRecord> {
        match row {
            Some(row) => run_metadata_from_row(&row),
            None => self.commit_conflict(id, expected).await,
        }
    }

    /// A commit that writes a head, a body row or a blob reference: one transaction, with the
    /// version check, the foreign-writer check and the CAS inside it.
    ///
    /// The run row is locked (`FOR UPDATE`) first, so two commits of one run serialize exactly
    /// where the CAS would serialize them, and a commit that writes nothing never opens the
    /// transaction (see [`commit_run`](Store::commit_run)).
    // The arguments are the update's own fields plus the statement's bound parameters: bundling
    // them in a struct would only move the same list one line down.
    #[allow(clippy::too_many_arguments)]
    async fn commit_parts(
        &self,
        id: RunId,
        expected: i64,
        params: &[&(dyn ToSql + Sync)],
        mut head: Option<Value>,
        body: Option<BodyWrite>,
        blobs: &[BlobId],
        t: Timestamp,
    ) -> StoreResult<RunRecord> {
        let mut client = self.conn().await?;
        let outcome: StoreResult<CommitOutcome> = async {
            let tx = client.transaction().await.map_err(classify)?;
            let stmt = tx
                .prepare_cached(&self.sql.commit_context)
                .await
                .map_err(classify)?;
            let Some(row) = tx.query_opt(&stmt, &[&id.0]).await.map_err(classify)? else {
                tx.rollback().await.map_err(classify)?;
                return Ok(CommitOutcome::Missing);
            };
            let version: i64 = decode_at(&row, 0)?;
            if version != expected {
                tx.rollback().await.map_err(classify)?;
                return Ok(CommitOutcome::Conflict(version as u64));
            }
            let current_head: Option<Value> = decode_at(&row, 3)?;
            let head_version: Option<i64> = decode_at(&row, 4)?;
            let plan = match body {
                Some(body) => Some(plan_body(
                    &mut head,
                    current_head.as_ref(),
                    head_version,
                    expected,
                    body,
                    t,
                )?),
                None => None,
            };
            if let Some(plan) = &plan {
                self.write_body(&tx, id, plan, expected).await?;
            }
            if !blobs.is_empty() {
                // One statement for the set; a digest named twice in one commit is one row.
                let mut seen = HashSet::new();
                let digests: Vec<String> = blobs
                    .iter()
                    .filter(|digest| seen.insert(digest.as_str()))
                    .map(|digest| digest.as_str().to_owned())
                    .collect();
                let stmt = tx
                    .prepare_cached(&self.sql.commit_blobs)
                    .await
                    .map_err(classify)?;
                tx.execute(&stmt, &[&id.0, &digests])
                    .await
                    .map_err(classify)?;
            }
            let head_sql = head.as_ref().map(storable);
            let head_version = expected + 1;
            let statement = if head_sql.is_some() {
                &self.sql.commit_run_head
            } else {
                &self.sql.commit_run
            };
            let stmt = tx.prepare_cached(statement).await.map_err(classify)?;
            let result = match &head_sql {
                Some(head) => {
                    let head_params: &[&(dyn ToSql + Sync)] = &[
                        params[0],
                        params[1],
                        params[2],
                        params[3],
                        params[4],
                        params[5],
                        params[6],
                        head.as_ref(),
                        &head_version,
                    ];
                    tx.query_opt(&stmt, head_params).await
                }
                None => tx.query_opt(&stmt, params).await,
            };
            let row = match result {
                Ok(row) => row,
                Err(err) => {
                    let _ = tx.rollback().await;
                    return Ok(CommitOutcome::Rejected(err));
                }
            };
            // The version check above and the row lock make this unreachable, but a CAS that
            // matched nothing must roll back rather than commit rows no head will ever name.
            let Some(row) = row else {
                tx.rollback().await.map_err(classify)?;
                return Ok(CommitOutcome::Conflict(expected as u64));
            };
            tx.commit().await.map_err(classify)?;
            Ok(CommitOutcome::Written(row, plan))
        }
        .await;
        // The connection is given back before a helper that needs another one runs.
        drop(client);
        match outcome? {
            CommitOutcome::Written(row, plan) => {
                // The superseded generations are collected only after the CAS: a commit that lost
                // names nothing, so it has nothing to supersede.
                if let Some(plan) = plan {
                    let _ = self.gc_body(id, plan.generation, t - BODY_GC_GRACE).await;
                }
                run_metadata_from_row(&row)
            }
            CommitOutcome::Missing => Err(StoreError::NotFound(id)),
            CommitOutcome::Conflict(actual) => Err(StoreError::Conflict {
                run: id,
                expected: expected as u64,
                actual,
            }),
            CommitOutcome::Rejected(err) => Err(self.commit_error(err, id).await?),
        }
    }

    /// Write the rows of one body plan inside the commit's transaction, resolving a slot another
    /// writer left: an identical message is adopted, one older than [`BODY_ORPHAN_GRACE`] is
    /// collected (once), anything else is a `Conflict`.
    async fn write_body(
        &self,
        tx: &deadpool_postgres::Transaction<'_>,
        id: RunId,
        plan: &BodyPlan,
        expected: i64,
    ) -> StoreResult<()> {
        let rows = &plan.rows[plan.start..];
        if rows.is_empty() {
            return Ok(());
        }
        let from = i32::try_from(plan.start)
            .map_err(|_| StoreError::InvalidInput("body start exceeds i32".into()))?;
        let to = i32::try_from(plan.rows.len())
            .map_err(|_| StoreError::InvalidInput("a transcript is longer than i32".into()))?;
        let idx = rows
            .iter()
            .map(|row| {
                i32::try_from(row.idx).map_err(|_| {
                    StoreError::InvalidInput(format!("body index {} exceeds i32::MAX", row.idx))
                })
            })
            .collect::<StoreResult<Vec<_>>>()?;
        let messages: Vec<Value> = rows
            .iter()
            .map(|row| storable(&row.message).into_owned())
            .collect();
        let written_at = sql_time(plan.written_at);
        let insert = tx
            .prepare_cached(&self.sql.body_insert)
            .await
            .map_err(classify)?;
        // One retry: the first pass may collect an orphaned attempt's rows and insert again. A
        // second duplicate is a live attempt (or an insert that cannot be completed).
        for pass in 0..2 {
            tx.execute(
                &insert,
                &[
                    &id.0,
                    &plan.generation,
                    &idx,
                    &messages,
                    &plan.writer,
                    &written_at,
                ],
            )
            .await
            .map_err(classify)?;
            let stmt = tx
                .prepare_cached(&self.sql.body_conflicts)
                .await
                .map_err(classify)?;
            let conflicts = tx
                .query(&stmt, &[&id.0, &plan.generation, &from, &to, &plan.writer])
                .await
                .map_err(classify)?;
            if conflicts.is_empty() {
                return Ok(());
            }
            let cutoff = plan.written_at - BODY_ORPHAN_GRACE;
            let mut orphans = Vec::new();
            for row in &conflicts {
                let index: i32 = decode_at(row, 0)?;
                let message: Value = decode_at(row, 1)?;
                let at: jiff::Timestamp = decode_at(row, 2)?;
                let position = usize::try_from(index)
                    .map_err(|_| StoreError::Corrupt(format!("negative body index {index}")))?;
                let row_expected = plan.rows.get(position).ok_or_else(|| {
                    StoreError::Corrupt(format!("body row {index} is outside the transcript"))
                })?;
                if message == *storable(&row_expected.message) {
                    // Another attempt wrote the same message at this slot: adopting it is
                    // indistinguishable from our own row, and the CAS decides whose head names it.
                    continue;
                }
                if Timestamp(at) < cutoff {
                    orphans.push(index);
                } else {
                    // A live attempt's differing row: the append cannot be completed.
                    return Err(StoreError::Conflict {
                        run: id,
                        expected: expected as u64,
                        actual: expected as u64,
                    });
                }
            }
            if orphans.is_empty() {
                return Ok(());
            }
            if pass == 1 {
                return Err(StoreError::Corrupt(format!(
                    "body generation {} of run {id}: a collected slot is still occupied",
                    plan.generation
                )));
            }
            let stmt = tx
                .prepare_cached(&self.sql.body_collect)
                .await
                .map_err(classify)?;
            tx.execute(&stmt, &[&id.0, &plan.generation, &orphans, &plan.writer])
                .await
                .map_err(classify)?;
        }
        Ok(())
    }

    /// A failed `commit_run`: a unique violation is the open-conversation index, and the run tells
    /// which conversation is busy; anything else is the driver's error.
    async fn commit_error(&self, err: tokio_postgres::Error, id: RunId) -> StoreResult<StoreError> {
        if err.code().map(|code| code.code()) == Some("23505") {
            // The only unique index an UPDATE can trip is the open-conversation one; look the
            // run up to report which conversation is busy.
            let run = self.load_run(id).await?.ok_or(StoreError::NotFound(id))?;
            return Ok(self.map_write_err(err, id, &run.agent, run.conversation_id.as_deref()));
        }
        Ok(self.map_write_err(err, id, "", None))
    }
}

// ---------------------------------------------------------------------------------------------
// The pool's numbers (ANR-1505): the one adapter with a real pool of its own.
// ---------------------------------------------------------------------------------------------

#[async_trait::async_trait]
impl adam_core::PoolStats for PgStore {
    async fn pool_numbers(&self) -> adam_core::StoreResult<adam_core::PoolNumbers> {
        let status = self.pool.status();
        let open = u64::try_from(status.size).unwrap_or(u64::MAX);
        let idle = u64::try_from(status.available).unwrap_or(u64::MAX);
        Ok(adam_core::PoolNumbers {
            open,
            idle,
            max: Some(u64::try_from(status.max_size).unwrap_or(u64::MAX)).filter(|max| *max > 0),
            // deadpool counts neither refusals nor timeouts; a number this adapter cannot observe is
            // not reported as zero-by-measurement but as zero-by-design, and the card that adds it
            // owes the pool a counter.
            timed_out: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_error::Classify;

    #[test]
    fn the_defaults_are_sixteen_connections_and_no_timeout() {
        assert_eq!(MIN_POOL_SIZE, 2);
        assert_eq!(DEFAULT_POOL_SIZE, 16);
        let pg = PgConfig::parse("postgres://u@h/d").expect("a URL");
        let store = PgStore::from_config(pg, 16).expect("a lazy store");
        assert_eq!(store.pool().status().max_size, 16);
        assert_eq!(store.statement_timeout_ms, 0);
    }

    #[test]
    fn settings_are_validated_before_a_pool_is_built() {
        let pg = PgConfig::parse("postgres://u@h/d").expect("a URL");
        let bad = PoolSettings {
            min_connections: 40,
            ..PoolSettings::default()
        };
        let err = PgStore::from_settings(pg.clone(), None, &bad).unwrap_err();
        assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
        assert!(err.to_string().contains("database.pool.minConnections"));
        let ok = PoolSettings {
            max_connections: 5,
            statement_timeout_ms: 1500,
            ..PoolSettings::default()
        };
        let store = PgStore::from_settings(pg, None, &ok).expect("a store");
        assert_eq!(store.pool().status().max_size, 5);
        assert_eq!(store.statement_timeout_ms, 1500);
    }

    /// The timeout is `SET LOCAL` in a transaction of the store's own, so a statement past it is
    /// cancelled as a transient error, the connection stays usable, and nothing is left on the
    /// session or sent as a start-up option.
    #[tokio::test]
    async fn the_statement_timeout_is_set_per_transaction_and_leaves_no_session_state() {
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
            return;
        };
        let settings = PoolSettings {
            max_connections: 2,
            statement_timeout_ms: 200,
            ..PoolSettings::default()
        };
        let store =
            PgStore::from_settings(PgConfig::parse(&url).unwrap(), None, &settings).unwrap();
        let mut conn = store.conn().await.unwrap();
        let sleep = conn.prepare_cached("SELECT pg_sleep(5)").await.unwrap();
        let err = classify(conn.query_one(&sleep, &[]).await.unwrap_err());
        assert_eq!(err.class(), ErrorClass::Transient, "{err:?}");
        let show = conn.prepare_cached("SHOW statement_timeout").await.unwrap();
        // Inside the store's transaction the bound is set; outside it the session has none.
        let inside: String = decode_at(&conn.query_one(&show, &[]).await.unwrap(), 0).unwrap();
        assert_eq!(inside, "200ms");
        let outside: String =
            decode_at(&conn.object.query_one(&show, &[]).await.unwrap(), 0).unwrap();
        assert_ne!(
            outside, "200ms",
            "SET LOCAL must not outlive its transaction"
        );
        drop(conn);
        let startup: String = {
            let c = store.pool().get().await.unwrap();
            let row = c.query_one("SHOW statement_timeout", &[]).await.unwrap();
            decode_at(&row, 0).unwrap()
        };
        assert_ne!(startup, "200ms", "no start-up option is sent");
    }

    /// The migration takes its session lock on the direct URL: with a pooled URL that nothing
    /// answers, `migrate` still succeeds, so it never touched the pool.
    #[tokio::test]
    async fn migrate_uses_the_direct_url_not_the_pool() {
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
            return;
        };
        let unreachable = PgConfig::parse("postgres://u@127.0.0.1:1/none").unwrap();
        let direct = PgConfig::parse(&url).unwrap();
        let store = PgStore::from_settings(unreachable, Some(direct), &PoolSettings::default())
            .unwrap()
            .with_table_prefix("pooltest_direct_")
            .unwrap();
        store.migrate().await.expect("migrated through directUrl");
    }

    #[test]
    fn the_store_keeps_blobs_and_bodies() {
        let pg = PgConfig::parse("postgres://u@h/d").expect("a URL");
        let store = PgStore::from_pool(pg.pool(1).expect("a lazy pool"));
        assert!(Store::keeps_blobs(&store));
        assert!(Store::keeps_bodies(&store));
    }

    #[tokio::test]
    async fn a_pool_size_out_of_range_is_refused_before_connecting() {
        // No server is needed: the size is checked before a connection is attempted.
        for size in [0, 1, MAX_POOL_SIZE + 1] {
            let err = PgStore::connect_with_pool_size("postgres://example.invalid/db", size)
                .await
                .unwrap_err();
            assert!(
                matches!(err, StoreError::InvalidInput(_)),
                "{size}: {err:?}"
            );
        }
    }

    /// The live statements are the checked-in schema fixture, whitespace-normalised, so a change
    /// to `Sql::new` cannot silently stop being the schema a database already has.
    /// `ADAM_WRITE_FIXTURE=1` rewrites the fixture instead of comparing (the migration is the
    /// source of truth; the fixture is what a database built by this release already has).
    /// `tests/fixtures/schema-v5.sql` stays: it is the pre-#361 schema the upgrade test applies.
    ///
    /// The fixture is named for its version, so a change to the statements, a function's included,
    /// that does not bump [`SCHEMA_VERSION`] shows in review as an edit of a released version's
    /// fixture: a start on a current schema runs no DDL, so such a change would never reach a
    /// database (ADR 0082, decision 10).
    #[test]
    fn the_statements_equal_the_version_11_fixture() {
        assert_eq!(
            SCHEMA_VERSION, 11,
            "a new version gets a fixture of its own"
        );
        let sql = Sql::new("adam_");
        assert!(
            sql.migrate.len() > 4,
            "the fixture must hold the whole migration"
        );
        let mut generated = String::from(
            "-- The schema version 11 that adam-store-postgres emits.\n\
             -- Regenerate with ADAM_WRITE_FIXTURE=1 cargo test -p adam-store-postgres --lib the_statements_equal_the_version_11_fixture\n",
        );
        generated.push_str(&sql.migrate.join(";\n\n"));
        generated.push_str(";\n");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/schema-v11.sql");
        if std::env::var_os("ADAM_WRITE_FIXTURE").is_some() {
            std::fs::write(path, &generated).expect("write the fixture");
        }
        let fixture = include_str!("../tests/fixtures/schema-v11.sql");
        assert_eq!(
            normalise(&(sql.migrate.join("; ") + ";")),
            normalise(fixture)
        );
    }

    /// ADR 0082, decision 11: 18.0 and later pass, anything older is `Invalid` (exit 78).
    #[test]
    fn the_floor_is_postgresql_18() {
        assert_eq!(MIN_SERVER_VERSION_NUM, 180_000);
        for ok in [180_000, 180_007, 190_000, 200_001] {
            check_server_version(ok, MIN_SERVER_VERSION_NUM)
                .unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        for old in [179_999, 170_006, 160_013, 120_022] {
            let err = check_server_version(old, MIN_SERVER_VERSION_NUM).unwrap_err();
            assert!(matches!(err, StoreError::InvalidInput(_)), "{old}: {err:?}");
            assert_eq!(err.class(), ErrorClass::Invalid, "{old}");
        }
        let message = check_server_version(170_006, MIN_SERVER_VERSION_NUM)
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("PostgreSQL 17.6 is older than 18"),
            "{message}"
        );
        assert!(message.contains("nothing was changed"), "{message}");
    }

    /// The store's half of ADR 0082 decision 4: each `AD` code becomes the variant of its row, and
    /// that variant's class is the class `adam_postgres::AdamSqlState` gives the code.
    #[test]
    fn each_refusal_is_the_variant_of_its_code_with_its_class() {
        let run = RunId(Uuid::new_v4());
        let call = Call {
            run,
            expected: 4,
            step: Some((7, "fetch")),
        };
        for state in AdamSqlState::ALL {
            let built = refusal(state, "the message", Some("search"), call).expect("built");
            assert_eq!(built.class(), state.class(), "{state}");
            match (state, built) {
                (AdamSqlState::InvalidInput, StoreError::InvalidInput(m))
                | (AdamSqlState::Corrupt, StoreError::Corrupt(m)) => assert_eq!(m, "the message"),
                (
                    AdamSqlState::NonDeterminism,
                    StoreError::NonDeterminism {
                        run: r,
                        seq,
                        recorded,
                        requested,
                    },
                ) => {
                    assert_eq!((r, seq), (run, 7));
                    assert_eq!(recorded, "search", "the recorded name is the DETAIL");
                    assert_eq!(requested, "fetch");
                }
                (
                    AdamSqlState::Conflict,
                    StoreError::Conflict {
                        run: r,
                        expected,
                        actual,
                    },
                ) => assert_eq!((r, expected, actual), (run, 4, 4)),
                (state, other) => panic!("{state} became {other:?}"),
            }
        }
        // A non-determinism the call cannot describe is left to `classify`, which gives it the
        // table's class.
        let no_step = Call { step: None, ..call };
        assert!(refusal(AdamSqlState::NonDeterminism, "m", None, no_step).is_none());
    }

    /// Whitespace runs collapse to one space; comment lines are dropped.
    fn normalise(sql: &str) -> String {
        let without_comments = sql
            .lines()
            .filter(|line| !line.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        without_comments
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[tokio::test]
    async fn sqlstates_are_classified_against_a_real_server() {
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
            return;
        };
        let config = PgConfig::parse(&url).expect("url");
        let pool = config.pool(1).expect("pool");
        let client = pool.get().await.expect("connect");
        for (state, want) in [
            ("40001", ErrorClass::Transient), // serialization failure
            ("40P01", ErrorClass::Transient), // deadlock
            ("08006", ErrorClass::Transient), // connection failure
            ("53300", ErrorClass::Transient), // too many connections
            ("57P01", ErrorClass::Transient), // admin shutdown
            ("42601", ErrorClass::Internal),  // syntax error
            ("23514", ErrorClass::Internal),  // check violation
            ("AD001", ErrorClass::Invalid),   // adam's own (ADR 0082 decision 4)
            ("AD002", ErrorClass::Corrupt),
            ("AD003", ErrorClass::Corrupt),
            ("AD004", ErrorClass::Conflict),
            ("AD005", ErrorClass::Internal), // an `AD` code this release does not know
        ] {
            let stmt =
                format!("DO $$ BEGIN RAISE EXCEPTION 'boom' USING ERRCODE = '{state}'; END $$");
            let err = client.batch_execute(&stmt).await.expect_err("it raises");
            assert_eq!(classify(err).class(), want, "SQLSTATE {state}");
        }
        // A real syntax error on a raw query, not a raised one.
        let err = client
            .batch_execute("SELEC 1")
            .await
            .expect_err("syntax error");
        assert_eq!(classify(err).class(), ErrorClass::Internal);

        // The store builds each `AD` code's variant from what the server sent: the message, and
        // for a non-determinism the recorded step's name in `DETAIL`.
        let run = RunId(Uuid::new_v4());
        let call = Call {
            run,
            expected: 3,
            step: Some((5, "fetch")),
        };
        for state in AdamSqlState::ALL {
            let stmt = format!(
                "DO $$ BEGIN RAISE EXCEPTION 'refused by the database' \
                 USING ERRCODE = '{state}', DETAIL = 'search'; END $$"
            );
            let err = client.batch_execute(&stmt).await.expect_err("it raises");
            let built = refused(err, call).expect("one of adam's codes");
            assert_eq!(built.class(), state.class(), "{state}");
            match built {
                StoreError::InvalidInput(m) | StoreError::Corrupt(m) => {
                    assert_eq!(m, "refused by the database", "{state}");
                }
                StoreError::NonDeterminism { recorded, .. } => assert_eq!(recorded, "search"),
                StoreError::Conflict { run: r, .. } => assert_eq!(r, run),
                other => panic!("{state} became {other:?}"),
            }
        }
        // PostgreSQL's own codes come back to the caller's mapping untouched.
        let err = client
            .batch_execute("DO $$ BEGIN RAISE EXCEPTION 'x' USING ERRCODE = '23505'; END $$")
            .await
            .expect_err("it raises");
        let back = refused(err, call).expect_err("not one of adam's");
        assert_eq!(back.code().map(|c| c.code()), Some("23505"));
    }

    /// ADR 0082, decision 11, on the one server CI runs: with the floor raised above the server's
    /// own version the migration is refused as an older server is, `Invalid`, and the database
    /// holds no object of the prefix afterwards (no table, no index, no function). The real thing,
    /// an older server, is `tests/functions.rs`'s `a_server_below_18_is_refused_before_any_ddl`.
    #[tokio::test]
    async fn a_server_below_the_floor_is_refused_before_any_ddl() {
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
            return;
        };
        let pool = PgConfig::parse(&url).expect("url").pool(2).expect("pool");
        let p = format!("adam_floor_{}_", &Uuid::new_v4().simple().to_string()[..12]);
        let store = PgStore::from_pool(pool.clone())
            .with_table_prefix(&p)
            .unwrap();
        let client = pool.get().await.unwrap();
        let actual: i32 = client
            .query_one("SELECT current_setting('server_version_num')::integer", &[])
            .await
            .unwrap()
            .get(0);
        let err = store.migrate_with_floor(actual + 1).await.unwrap_err();
        assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
        assert_eq!(err.class(), ErrorClass::Invalid);
        let objects: i64 = client
            .query_one(
                "SELECT (SELECT count(*) FROM pg_class WHERE starts_with(relname::text, $1))
                      + (SELECT count(*) FROM pg_proc WHERE starts_with(proname::text, $1))",
                &[&p],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(objects, 0, "a refused migration created something");
        // The same store on the real floor migrates: the refusal was the floor and nothing else.
        store.migrate().await.unwrap();
        for table in [
            "body", "run_blob", "blob", "push", "journal", "runs", "meta",
        ] {
            let _ = client
                .batch_execute(&format!("DROP TABLE IF EXISTS {p}{table} CASCADE"))
                .await;
        }
    }

    /// The version 3 -> 4 listing index is rebuilt without taking `runs` from live traffic: a
    /// concurrent build and drop take `SHARE UPDATE EXCLUSIVE`, which a writer's `ROW EXCLUSIVE`
    /// does not conflict with, so a write beside them completes. The non-concurrent pair took
    /// `ACCESS EXCLUSIVE` for the drop and `SHARE` for the build, and every write queued behind
    /// the whole build.
    #[tokio::test]
    async fn the_listing_index_upgrade_does_not_wait_for_live_traffic() {
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
            return;
        };
        let config = PgConfig::parse(&url).expect("url");
        let pool = config.pool(4).expect("pool");
        let p = format!(
            "adam_online_{}_",
            &Uuid::new_v4().simple().to_string()[..12]
        );
        let store = PgStore::from_pool(pool.clone())
            .with_table_prefix(&p)
            .unwrap();
        store.migrate().await.unwrap();
        // Put the database back at version 3: the old index, and no new one.
        for stmt in [
            format!("DROP INDEX {p}runs_list_status"),
            format!(
                "CREATE INDEX {p}runs_list ON {p}runs (agent, (conversation_id COLLATE \"C\"),
                                                        updated_at DESC, id DESC)
                 WHERE conversation_id IS NOT NULL"
            ),
            format!("UPDATE {p}meta SET value = '3' WHERE key = 'schema_version'"),
        ] {
            pool.get()
                .await
                .unwrap()
                .batch_execute(&stmt)
                .await
                .unwrap();
        }

        // A writer holds its table lock open. A concurrent build runs beside it; a non-concurrent
        // one queues for `ACCESS EXCLUSIVE`/`SHARE` and a write queues behind it.
        let mut writer = pool.get().await.unwrap();
        let tx = writer.transaction().await.unwrap();
        tx.batch_execute(&format!("LOCK TABLE {p}runs IN ROW EXCLUSIVE MODE"))
            .await
            .unwrap();

        let upgrade = {
            let store = store.clone();
            let pool = pool.clone();
            tokio::spawn(async move {
                let mut client = Object::take(pool.get().await.expect("a connection"));
                store.upgrade_listing_index(&mut client).await
            })
        };
        // Wait until the build holds its `SHARE UPDATE EXCLUSIVE` lock on `runs`: from then on the
        // probe below runs beside the DDL itself, not before or after it. (A non-concurrent build
        // asks for `SHARE`/`ACCESS EXCLUSIVE` instead, so this wait times out and the test fails.)
        let build_started = async {
            loop {
                let client = pool.get().await.unwrap();
                let held: i64 = client
                    .query_one(
                        "SELECT count(*) FROM pg_locks
                          WHERE locktype = 'relation' AND relation = to_regclass($1)
                            AND mode = 'ShareUpdateExclusiveLock' AND granted",
                        &[&format!("{p}runs")],
                    )
                    .await
                    .unwrap()
                    .get(0);
                if held > 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), build_started)
            .await
            .expect("the upgrade never took its ShareUpdateExclusiveLock on runs");
        let probe = Uuid::new_v4();
        let client = pool.get().await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(2),
            client.batch_execute(&format!(
                "INSERT INTO {p}runs (id, agent, status, state, version, created_at, updated_at)
                 VALUES ('{probe}', 'probe', 'runnable', '{{}}'::jsonb, 1, now(), now())"
            )),
        )
        .await
        .expect("a write waited for the listing-index upgrade")
        .expect("the write");
        assert!(
            !upgrade.is_finished(),
            "the upgrade finished before the probe, so the probe proved nothing"
        );

        // The build waits for the writer's transaction to end, not the other way round.
        tx.rollback().await.unwrap();
        upgrade.await.unwrap().expect("the listing index upgrade");
        let client = pool.get().await.unwrap();
        let written: i64 = client
            .query_one(
                &format!("SELECT count(*) FROM {p}runs WHERE id = $1"),
                &[&probe],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(written, 1, "the write landed beside the build");

        let valid: Option<bool> = client
            .query_opt(
                "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)",
                &[&format!("{p}runs_list_status")],
            )
            .await
            .unwrap()
            .map(|row| row.get(0));
        assert_eq!(valid, Some(true), "the new index is valid");
        let old: Option<String> = client
            .query_opt(
                "SELECT indexdef FROM pg_indexes
                  WHERE schemaname = current_schema() AND indexname = $1",
                &[&format!("{p}runs_list")],
            )
            .await
            .unwrap()
            .map(|row| row.get(0));
        assert_eq!(old, None, "the version 3 index was dropped");

        for table in ["push", "journal", "runs", "meta"] {
            let _ = client
                .batch_execute(&format!("DROP TABLE IF EXISTS {p}{table} CASCADE"))
                .await;
        }
    }
}
