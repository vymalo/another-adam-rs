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
//! * `adam_memory_lesson` (schema version 10, [ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md)'s
//!   L2): the lessons of an L2 memory, keyed `(scope, audience, root_cause)`. It is created by
//!   **every** migration, whatever the `memory` feature says, so a binary that stamps version 10
//!   never leaves a feature-enabled one on a schema with no table. Written and read by `PgMemory`
//!   (feature `memory`).
//!
//! # Concurrency
//!
//! * Every store operation is one call of a database function ([ADR
//!   0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)):
//!   the Rust side binds the parameters, calls, and maps the columns and the error codes.
//! * A commit locks the run row (`FOR NO KEY UPDATE`) before it compares the version, so two commits
//!   of one version serialise there: one wins, the others get `Conflict` with the winner's version
//!   and write nothing. Blob references and body rows are written in the same call.
//! * Claiming uses `FOR NO KEY UPDATE SKIP LOCKED`, so concurrent workers split the due runs between
//!   them instead of queueing on the same rows. A pinned claim adds `owner IS NULL OR owner =
//!   $worker` and sets `owner` in the same statement. A lease call names its owner.
//! * "One open run per conversation" is a partial unique index, so it holds even across processes.
//! * A journal append is `INSERT .. ON CONFLICT DO NOTHING`, then a read of the winner, in one call.
//! * Push configurations are claimed like runs (`SKIP LOCKED`) and committed under their own row lock
//!   and version; putting an id again is one upsert that bumps the version.
//! * A blob is written once (`INSERT .. ON CONFLICT DO NOTHING`): the bytes behind a digest never
//!   change, so a retried put is one no-op.
//!
//! No transaction is held open while agent code runs.
//!
//! # Driver
//!
//! The statements, the tables and the wire bytes are the ones `sqlx` wrote; only the driver
//! changed ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)).
//! Statements are prepared once per connection (`prepare_cached`), time columns bind
//! `adam_core::time::Timestamp` directly through `postgres-types`' `with-jiff-0_2`, and the
//! migration and the notification listener take a connection out of the pool (`Object::take`)
//! so a session lock or a `LISTEN` never returns to it.

mod functions;
#[cfg(feature = "pgmq")]
mod queued;
#[cfg(feature = "pgmq")]
pub use queued::WriteQueueSettings;

#[cfg(feature = "memory")]
mod evidence;
#[cfg(feature = "memory")]
mod memory;

#[cfg(feature = "memory")]
pub use evidence::PgEvidence;
#[cfg(feature = "memory")]
pub use memory::PgMemory;

use adam_cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use adam_core::store::{add_ttl, now, storable, truncate_ms};
use adam_core::time::Timestamp;
use adam_core::{
    BlobId, BodyRow, ClaimScope, ConversationScope, JournalEntry, Lease, NewPushConfig, NewRun,
    PushProgress, PushRecord, PushState, RunHeader, RunId, RunQuery, RunRecord, RunStatus,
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
///   ([ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md),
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
///   0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md),
///   decision 4). Created by **every** migration, whatever the `memory` feature says: a binary
///   built without the feature that stamps version 10 must not leave a feature-enabled binary on a
///   schema with no table. Indexed by `(scope, audience, updated DESC, root_cause)` where `state =
///   'active'`, the recall scan; `PgMemory` (feature `memory`) reads and writes it.
/// * 11: `journal.signature`, the runtime's signature of a journal entry ([ADR
///   0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md), decision 2), nullable so a
///   journal written before it replays as it is. Additive and metadata-only: a fresh database gets
///   the column in its `CREATE TABLE`, a version 10 one from `ADD COLUMN IF NOT EXISTS`.
/// * 12: slices P3, P4 and P5 of ADR 0082 and K1 of [ADR
///   0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md):
///   `runs.last_write_key` (the idempotency key of a run's last commit, nullable) and the functions
///   `<prefix>sched_at` (when a run is due; the create statement calls it), `<prefix>journal_put`
///   (the append, the winner's read and the non-determinism check) and `<prefix>commit_run` (the
///   version compare, the body plan and write, the blob references, the update and the collection
///   of superseded generations, in one call).
/// * 13: the rest of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)'s
///   functions: every read, the create, the lease calls, the listings, the push configuration
///   calls, the blob calls (R1), the push claim and commit (P6), the purge batch, the blob sweep
///   batch and the body collection (P7), and the memory's record, recall and retire (M1);
///   `commit_run` takes the first row's index (`in_body_from`), so a commit sends only the rows
///   after the run's body length, and answers `need_rows` to a hint that was too high. No table
///   changes.
/// * 14: `gc_body` never collects the generation the run's head names, whatever `keep` it is
///   given (the function only; no table changes). A head no longer names rows that a collection
///   removed, so an append after it cannot succeed with rows missing.
pub const SCHEMA_VERSION: i32 = 14;

/// The oldest server [`Store::migrate`] accepts, as PostgreSQL's `server_version_num`: 18.0, the
/// floor of [ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md)
/// (decision 11). An older server is refused with [`StoreError::InvalidInput`] (class `Invalid`,
/// exit 78 in a binary) before any lock or DDL, so it is never half-migrated.
pub const MIN_SERVER_VERSION_NUM: i32 = 180_000;

// The grace periods of the body write (five minutes before a foreign attempt's row is an orphan,
// one hour before a superseded generation is collected) are the `interval`s of the `commit_run`
// function.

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

/// How a store applies the writes the queue path carries (the commit and the journal append).
///
/// `Direct`, the default, calls the database function from the caller's task. `Queue` (feature
/// `pgmq`, [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
/// decision 3) sends the write as a pgmq message that a consumer applies by calling **the same
/// function**; the store refuses to prepare (`migrate`) without pgmq in the database. The host reads
/// `ADAM_STORE_WRITE_PATH` and passes the value; this crate reads no environment variable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WritePath {
    /// The caller's task calls the function.
    #[default]
    Direct,
    /// The write is a message on a pgmq queue.
    Queue,
}

impl WritePath {
    /// `direct` or `queue`, in any letter case; `None` for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "direct" => Some(Self::Direct),
            "queue" => Some(Self::Queue),
            _ => None,
        }
    }

    /// The setting's text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Queue => "queue",
        }
    }
}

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
    /// The body length this store last saw per run: a hint of where a commit's new rows start.
    body_hints: BodyHints,
    /// The table-name prefix (`adam_` by default): the queue path names its queues after it.
    #[cfg(feature = "pgmq")]
    prefix: String,
    /// How the commit and the journal append are applied.
    write_path: WritePath,
    /// The pgmq path, when `write_path` is [`WritePath::Queue`].
    #[cfg(feature = "pgmq")]
    queue: Option<queued::Queued>,
    #[cfg(feature = "pgmq")]
    queue_settings: WriteQueueSettings,
}

/// The transcript length (`body.len`) this store last wrote or read for a run, so a commit sends
/// only the rows after it. **A hint, never a fact**: the commit function computes the real start
/// under the run's lock and refuses a hint that is too high (`need_rows`), so a stale or missing
/// entry costs bytes, never correctness. Bounded: a full map is emptied.
#[derive(Clone, Debug, Default)]
struct BodyHints(Arc<Cell<std::collections::HashMap<Uuid, usize>>>);

impl BodyHints {
    const MAX: usize = 4096;

    fn get(&self, run: Uuid) -> Option<usize> {
        self.0.read(|state| state.get(&run).copied())
    }

    fn set(&self, run: Uuid, len: usize) {
        self.0.with(|map| {
            if map.len() >= Self::MAX && !map.contains_key(&run) {
                map.clear();
            }
            map.insert(run, len);
        })
    }

    fn forget(&self, run: Uuid) {
        self.0.with(|state| state.remove(&run));
    }

    /// Learn from a record a reader was served: a head names `body.len`.
    fn learn(&self, record: &RunRecord) {
        let len = record
            .state
            .get("body")
            .and_then(|body| body.get("len"))
            .and_then(Value::as_u64)
            .and_then(|len| usize::try_from(len).ok());
        if let Some(len) = len {
            self.set(record.id.0, len);
        }
    }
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
        let path = self.write_path;
        #[cfg(feature = "pgmq")]
        let settings = self.queue_settings;
        let store = Self::build(
            self.pool,
            prefix.to_owned(),
            self.direct,
            self.statement_timeout_ms,
        );
        #[cfg(feature = "pgmq")]
        let store = store.with_write_queue(settings)?;
        store.with_write_path(path)
    }

    /// Choose how the commit and the journal append are applied (see [`WritePath`]). Call it after
    /// [`with_table_prefix`](Self::with_table_prefix) and `from_settings` (the queues are named
    /// after the prefix; `with_table_prefix` keeps the choice).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for [`WritePath::Queue`] in a build without the `pgmq` feature
    /// (fail closed: the setting is never silently ignored).
    pub fn with_write_path(mut self, path: WritePath) -> StoreResult<Self> {
        match path {
            WritePath::Direct => {
                self.write_path = WritePath::Direct;
                #[cfg(feature = "pgmq")]
                {
                    self.queue = None;
                }
                Ok(self)
            }
            WritePath::Queue => {
                #[cfg(feature = "pgmq")]
                {
                    self.queue = Some(queued::Queued::new(
                        self.pool.clone(),
                        &self.prefix,
                        self.queue_settings,
                        self.statement_timeout_ms,
                        &self.sql.commit_run,
                        &self.sql.journal_put,
                    )?);
                    self.write_path = WritePath::Queue;
                    Ok(self)
                }
                #[cfg(not(feature = "pgmq"))]
                {
                    Err(StoreError::InvalidInput(
                        "ADAM_STORE_WRITE_PATH=queue needs a build with the `pgmq` feature of \
                         adam-store-postgres"
                            .into(),
                    ))
                }
            }
        }
    }

    /// The write path this store applies.
    #[must_use]
    pub fn write_path(&self) -> WritePath {
        self.write_path
    }

    /// The pgmq queue a run's commits and journal appends go to (a hash of the run id, the same in
    /// every process), or `None` on the direct path. For an operator who reads the queue and for
    /// the tests that send a message by hand.
    #[cfg(feature = "pgmq")]
    #[must_use]
    pub fn write_queue_of(&self, run: RunId) -> Option<String> {
        self.queue.as_ref().map(|queue| queue.name_of(run))
    }

    /// The queue path's settings: how many queues, the visibility timeout and how long a caller
    /// waits. Rebuilds the queue path when it is on.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`] for a setting out of range.
    #[cfg(feature = "pgmq")]
    pub fn with_write_queue(mut self, settings: WriteQueueSettings) -> StoreResult<Self> {
        settings.validate()?;
        self.queue_settings = settings;
        if self.write_path == WritePath::Queue {
            return self.with_write_path(WritePath::Queue);
        }
        Ok(self)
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
            #[cfg(feature = "pgmq")]
            prefix,
            direct,
            statement_timeout_ms,
            body_hints: BodyHints::default(),
            write_path: WritePath::Direct,
            #[cfg(feature = "pgmq")]
            queue: None,
            #[cfg(feature = "pgmq")]
            queue_settings: WriteQueueSettings::default(),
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
        if let Some(db) = err.as_db_error()
            && let Some(mapped) = self.map_write_code(
                db.code().code(),
                db.constraint().unwrap_or_default(),
                run,
                agent,
                conversation,
            )
        {
            return mapped;
        }
        classify(err)
    }

    /// The store's own error for a SQLSTATE and constraint name a write can raise, `None` for any
    /// other (the caller classifies the driver's error). Shared by the direct path, which has the
    /// driver's error, and the queue path, which has what a consumer recorded.
    fn map_write_code(
        &self,
        code: &str,
        constraint: &str,
        run: RunId,
        agent: &str,
        conversation: Option<&str>,
    ) -> Option<StoreError> {
        if code == "23505" {
            if constraint == self.sql.open_conversation_index {
                return Some(StoreError::ConversationBusy {
                    agent: agent.to_owned(),
                    conversation_id: conversation.unwrap_or_default().to_owned(),
                });
            }
            if constraint == self.sql.runs_pkey {
                return Some(StoreError::AlreadyExists(run));
            }
        }
        if code == "23503" {
            return Some(StoreError::NotFound(run));
        }
        if matches!(code, "22P05" | "22021") {
            return Some(StoreError::InvalidInput(
                "PostgreSQL cannot store a character of this value (a NUL in JSONB, or a \
                 character the database encoding cannot hold): a NUL is a bug, since \
                 adam_core::storable replaces it before every write"
                    .into(),
            ));
        }
        None
    }
}

/// What a call knows when one of the store's functions refuses with an `AD` SQLSTATE: the run it
/// names, the version a commit expected, and the journal step a `journal_put` asked for.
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

/// The DDL of `<prefix>memory_lesson` (schema version 10, ADR 0081's L2): the table of L2 lessons,
/// the partial index a recall scans, and (schema version 13, ADR 0094 M1) the functions that read
/// and write it. In **every** migration ([`Sql::migrate`]), whatever the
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
    .chain(functions::memory_functions(p))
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
    body_list: Arc<str>,
    gc_body: Arc<str>,
    open_run: Arc<str>,
    journal_get: Arc<str>,
    journal_put: Arc<str>,
    commit_run: Arc<str>,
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
    put_blob: Arc<str>,
    get_blob: Arc<str>,
    blob_exists: Arc<str>,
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
        // Schema version 12 adds `last_write_key` (K1, ADR 0094) after `served`, so a fresh and an
        // upgraded table end with the same columns in the same order, and the functions of P3 to
        // P5: `sched_at`, `journal_put` and `commit_run`. The column comes before the functions
        // that name it.
        migrate.push(Arc::from(format!(
            "ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS last_write_key TEXT"
        )));
        // The version 12 contract of `commit_run` (no `in_body_from`) was never released; an
        // upgraded development database must not keep it beside the new one.
        migrate.push(Arc::from(format!(
            "DROP FUNCTION IF EXISTS {p}commit_run(uuid, bigint, text, jsonb, timestamptz, timestamptz, text, jsonb, boolean, uuid, uuid, int[], jsonb[], text[])"
        )));
        let migrate_functions: Vec<Arc<str>> = vec![
            Arc::from(sched_at_function(p)),
            Arc::from(claim_due_function(p, &runs)),
            Arc::from(journal_put_function(p, &runs, &journal)),
            Arc::from(commit_run_function(p, &runs, &body, &run_blob)),
        ];
        migrate.extend(migrate_functions);
        migrate.extend(functions::run_store_functions(p).into_iter().map(Arc::from));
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
            // Every store operation is one call of a database function (ADR 0094, decision 1;
            // the functions are `functions.rs` and, for the four of ADR 0082, this file). The
            // statement names the columns the Rust side decodes and nothing else.
            insert_run: Arc::from(format!(
                "SELECT {RUN_METADATA_COLUMNS} FROM {p}create_run($1, $2, $3, $4, $5, $6, $7, $8)"
            )),
            load_run: Arc::from(format!(
                "SELECT {} FROM {p}load_run($1)",
                served_columns("")
            )),
            // The observer's read: the same document as `load_run`, its own function so a later
            // release can make the observer cheaper than the worker. Never a body row.
            load_head: Arc::from(format!(
                "SELECT {} FROM {p}load_head($1)",
                served_columns("")
            )),
            run_header: Arc::from(format!(
                "SELECT {RUN_HEADER_COLUMNS} FROM {p}run_header($1)"
            )),
            body_list: Arc::from(format!("SELECT idx, message FROM {p}body_list($1, $2)")),
            gc_body: Arc::from(format!("SELECT {p}gc_body($1, $2, $3)")),
            open_run: Arc::from(format!(
                "SELECT {} FROM {p}open_run($1, $2)",
                served_columns("")
            )),
            journal_get: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at FROM {p}journal_get($1, $2)"
            )),
            // The append is a function (schema version 12, slice P4): the insert, the winner's
            // read and the non-determinism check are one call.
            journal_put: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at
                   FROM {p}journal_put($1, $2, $3, $4, $5, $6, $7)"
            )),
            // The commit is a function (schema version 12, slices P3 and P5, and K1): the version
            // compare, the body plan and write, the blob references, the update and the
            // collection of superseded generations are one call.
            commit_run: Arc::from(format!(
                "SELECT outcome, actual, {RUN_METADATA_COLUMNS}
                   FROM {p}commit_run($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)"
            )),
            journal_list: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at FROM {p}journal_list($1)"
            )),
            claim_due: Arc::from(format!(
                "SELECT {} FROM {p}claim_due($1, $2, $3, $4, $5, $6, $7)",
                served_columns("")
            )),
            renew_lease: Arc::from(format!("SELECT {p}renew_lease($1, $2, $3, $4) AS renewed")),
            release_lease: Arc::from(format!("SELECT {p}release_lease($1, $2)")),
            lease_until: Arc::from(format!("SELECT {p}lease_until($1) AS lease_until")),
            activity: Arc::from(format!(
                "SELECT busy, next_due_at FROM {p}activity($2, $1)"
            )),
            purge: Arc::from(format!(
                "SELECT purged_runs, purged_blobs FROM {p}purge_finished($1, $2, $3)"
            )),
            list_prefix: Arc::from(format!(
                "SELECT {} FROM {p}list_runs_prefix($1, $2, $3, $4, $5, $6, $7, $8)",
                served_columns("")
            )),
            list_exact: Arc::from(format!(
                "SELECT {} FROM {p}list_runs_exact($1, $2, $3, $4, $5, $6, $7)",
                served_columns("")
            )),
            count_prefix: Arc::from(format!(
                "SELECT {p}count_runs_prefix($1, $2, $3, $4, $5) AS count"
            )),
            count_exact: Arc::from(format!(
                "SELECT {p}count_runs_exact($1, $2, $3, $4) AS count"
            )),
            push_put: Arc::from(format!(
                "SELECT {PUSH_COLUMNS} FROM {p}push_put($1, $2, $3, $4, $5, $6, $7)"
            )),
            push_list: Arc::from(format!("SELECT {PUSH_COLUMNS} FROM {p}push_list($1)")),
            push_delete: Arc::from(format!("SELECT {p}push_delete($1, $2) AS deleted")),
            push_claim: Arc::from(format!(
                "SELECT {PUSH_COLUMNS} FROM {p}push_claim_due($1, $2, $3, $4, $5)"
            )),
            push_commit: Arc::from(format!(
                "SELECT outcome, actual, {PUSH_COLUMNS} FROM {p}push_commit($1, $2, $3, $4, $5, $6, $7, $8, $9)"
            )),
            put_blob: Arc::from(format!("SELECT {p}put_blob($1, $2, $3)")),
            get_blob: Arc::from(format!("SELECT {p}get_blob($1) AS bytes")),
            blob_exists: Arc::from(format!("SELECT {p}blob_stored($1) AS exists")),
            purge_blobs: Arc::from(format!("SELECT {p}purge_blobs($1, $2) AS purged")),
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
                  FOR NO KEY UPDATE SKIP LOCKED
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

/// `<prefix>sched_at(status, wake_at, updated_at)` (schema version 12, ADR 0082 slice P3): when a
/// run is due, the rule of `adam_core::store::sched_at`: runnable at its wake time or, with none,
/// its last update; parked at its wake time; done and failed never. `IMMUTABLE`: a pure function
/// of its arguments, so the create statement and the commit function share one rule.
fn sched_at_function(p: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}sched_at(
             in_status text, in_wake_at timestamptz, in_updated_at timestamptz)
         RETURNS timestamptz
         LANGUAGE sql IMMUTABLE
         RETURN CASE in_status
                    WHEN 'runnable' THEN COALESCE(in_wake_at, in_updated_at)
                    WHEN 'parked' THEN in_wake_at
                    ELSE NULL
                END"
    )
}

/// `<prefix>journal_put(run, seq, name, ok, payload, signature, recorded_at)` (schema version 12,
/// ADR 0082 slice P4): record a step once. The first writer of `(run, seq)` wins; a later one
/// receives the winner's row, and a different step name is `AD002` (non-determinism) with the
/// recorded name as the error's `DETAIL`. PL/pgSQL, `VOLATILE`: the winner is read by a second
/// statement, which takes a fresh snapshot, so a write another transaction has just committed is
/// seen. A missing run is the foreign key's `23503`, which the caller maps to `NotFound`. The
/// signature is stored byte for byte (ADR 0068).
fn journal_put_function(p: &str, runs: &str, journal: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}journal_put(
             in_run uuid, in_seq bigint, in_name text, in_ok boolean, in_payload jsonb,
             in_signature text, in_recorded_at timestamptz)
         RETURNS TABLE (seq bigint, name text, ok boolean, payload jsonb, signature text,
                        recorded_at timestamptz)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         BEGIN
             -- The run row first, in the weakest mode that keeps the run from being deleted under
             -- the append (what the foreign key takes anyway): it conflicts with neither a commit's
             -- `FOR NO KEY UPDATE` nor another append. A missing run falls through to the foreign
             -- key's `23503`.
             PERFORM 1 FROM {runs} r WHERE r.id = in_run FOR KEY SHARE;
             INSERT INTO {journal} AS j (run_id, seq, name, ok, payload, signature, recorded_at)
             VALUES (in_run, in_seq, in_name, in_ok, in_payload, in_signature, in_recorded_at)
             ON CONFLICT (run_id, seq) DO NOTHING
             RETURNING j.seq, j.name, j.ok, j.payload, j.signature, j.recorded_at
             INTO seq, name, ok, payload, signature, recorded_at;
             IF FOUND THEN
                 RETURN NEXT;
                 RETURN;
             END IF;
             -- Someone else recorded this step first: theirs is the truth.
             SELECT j.seq, j.name, j.ok, j.payload, j.signature, j.recorded_at
               INTO seq, name, ok, payload, signature, recorded_at
               FROM {journal} j WHERE j.run_id = in_run AND j.seq = in_seq;
             IF NOT FOUND THEN
                 RAISE EXCEPTION 'journal entry %/% vanished', in_run, in_seq
                       USING ERRCODE = 'AD003';
             END IF;
             IF name <> in_name THEN
                 RAISE EXCEPTION 'the journal of run % holds another step at %', in_run, in_seq
                       USING ERRCODE = 'AD002', DETAIL = name;
             END IF;
             RETURN NEXT;
         END
         $fn$"
    )
}

/// `<prefix>commit_run(..)` (schema version 12, ADR 0082 slices P3 and P5, and ADR 0094 K1): one
/// commit, one call. It locks the run row (`FOR NO KEY UPDATE`: the commit changes no key column,
/// so a journal or body insert's foreign-key check is not blocked), then:
///
/// * the run is missing: outcome `missing`; its version is not `in_expected`: outcome `conflict`
///   with the version that won (`actual`), or, when `in_write_key` equals the key of the run's last
///   commit and the version is `in_expected + 1`, outcome `replayed` with the recorded record and
///   nothing written (K1: the retry of a commit that landed). A lost race is an answer, not an
///   error, and is reported before anything is written;
/// * with a body (`in_has_body`): the rows' indexes must be their positions and the append must not
///   start past the rows (`AD001`); the generation is the caller's, else the current head's when
///   the head is current, else a new one; only the rows after the head's `len` are written (a new
///   generation writes all). The caller sends only the rows from `in_body_from` (its hint of that
///   `len`, `0` to send all): a start below the hint is the outcome `need_rows` with the start in
///   `actual`, nothing written, and the caller sends again from there; a row another attempt left at a slot is adopted when it holds the same
///   message (`jsonb` equality), collected once when it is older than five minutes, and a fresh
///   different one is `AD004` (the rows written so far roll back with the statement); a slot still
///   occupied after a collection is `AD003`; the head's `body` is patched to `{generation, len}`
///   (`AD001` when the head has none);
/// * blob references are added once per digest;
/// * the run is updated (`sched_at` by the `sched_at` function; the head and its version only when
///   a head is given; the write key always), and a commit with a body then collects the
///   generations it superseded after one hour, best effort (a failure there never fails the
///   commit).
///
/// `jsonb` arguments: a head or state is bound as the caller's `storable` value, an absent head is
/// SQL `NULL`. Every time is the caller's (`in_now`). A unique violation of the open-conversation
/// index (a status change that opens a second run of a conversation) is raised as the server
/// raises it, and the caller maps it.
fn commit_run_function(p: &str, runs: &str, body: &str, run_blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}commit_run(
             in_id uuid, in_expected bigint, in_status text, in_state jsonb,
             in_wake_at timestamptz, in_now timestamptz, in_write_key text, in_head jsonb,
             in_has_body boolean, in_body_generation uuid, in_writer uuid,
             in_body_from int, in_body_idx int[], in_body_messages jsonb[], in_blobs text[])
         RETURNS TABLE (outcome text, actual bigint, id uuid, agent text, conversation_id text,
                        parent_id uuid, status text, wake_at timestamptz, version bigint,
                        created_at timestamptz, updated_at timestamptz)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         DECLARE
             v_version bigint;
             v_cur_head jsonb;
             v_head_version bigint;
             v_last_key text;
             v_head jsonb := in_head;
             v_gen uuid;
             v_cur_gen uuid;
             v_cur_len bigint;
             v_start bigint;
             v_n int;
             v_pass int;
             v_live bigint;
             v_orphans int[];
             v_bad_pos bigint;
             v_bad_idx int;
         BEGIN
             SELECT r.version, CASE WHEN in_has_body THEN r.head END, r.head_version, r.last_write_key
               INTO v_version, v_cur_head, v_head_version, v_last_key
               FROM {runs} r WHERE r.id = in_id FOR NO KEY UPDATE;
             IF NOT FOUND THEN
                 outcome := 'missing';
                 RETURN NEXT;
                 RETURN;
             END IF;
             IF v_version <> in_expected THEN
                 IF in_write_key IS NOT NULL AND v_version = in_expected + 1
                    AND v_last_key = in_write_key THEN
                     outcome := 'replayed';
                     SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at,
                            r.version, r.created_at, r.updated_at
                       INTO id, agent, conversation_id, parent_id, status, wake_at, version,
                            created_at, updated_at
                       FROM {runs} r WHERE r.id = in_id;
                     RETURN NEXT;
                     RETURN;
                 END IF;
                 outcome := 'conflict';
                 actual := v_version;
                 RETURN NEXT;
                 RETURN;
             END IF;

             IF in_has_body THEN
                 v_n := COALESCE(in_body_from, 0) + COALESCE(cardinality(in_body_idx), 0);
                 SELECT COALESCE(in_body_from, 0) + t.pos - 1, t.idx INTO v_bad_pos, v_bad_idx
                   FROM unnest(in_body_idx) WITH ORDINALITY AS t(idx, pos)
                  WHERE t.idx <> COALESCE(in_body_from, 0) + t.pos - 1 ORDER BY t.pos LIMIT 1;
                 IF FOUND THEN
                     RAISE EXCEPTION 'body row % has index %', v_bad_pos, v_bad_idx
                           USING ERRCODE = 'AD001';
                 END IF;
                 -- The generation the current head names, when that head is current.
                 IF v_head_version = in_expected AND jsonb_typeof(v_cur_head -> 'body') = 'object'
                    AND (v_cur_head #>> '{{body,generation}}') ~* '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$'
                    AND jsonb_typeof(v_cur_head #> '{{body,len}}') = 'number'
                    AND (v_cur_head #>> '{{body,len}}') ~ '^[0-9]{{1,18}}$' THEN
                     v_cur_gen := (v_cur_head #>> '{{body,generation}}')::uuid;
                     v_cur_len := (v_cur_head #>> '{{body,len}}')::bigint;
                 END IF;
                 v_gen := COALESCE(in_body_generation, v_cur_gen, gen_random_uuid());
                 v_start := CASE WHEN in_body_generation IS NOT NULL OR v_cur_gen IS NULL
                                 THEN 0 ELSE v_cur_len END;
                 IF v_start > v_n THEN
                     RAISE EXCEPTION 'the body append starts at %, past the % rows given',
                           v_start, v_n USING ERRCODE = 'AD001';
                 END IF;
                 IF v_start < COALESCE(in_body_from, 0) THEN
                     -- The caller sent rows from its hint and the run needs earlier ones: nothing
                     -- is written, and `actual` names the first row the caller must send.
                     outcome := 'need_rows';
                     actual := v_start;
                     RETURN NEXT;
                     RETURN;
                 END IF;
                 IF v_head IS NOT NULL THEN
                     IF jsonb_typeof(v_head -> 'body') IS DISTINCT FROM 'object' THEN
                         RAISE EXCEPTION 'a v5 head must carry a body object'
                               USING ERRCODE = 'AD001';
                     END IF;
                     v_head := jsonb_set(
                         jsonb_set(v_head, '{{body,generation}}', to_jsonb(v_gen::text)),
                         '{{body,len}}', to_jsonb(v_n));
                 END IF;
                 IF v_start < v_n THEN
                     FOR v_pass IN 0..1 LOOP
                         INSERT INTO {body} (run_id, generation, idx, message, writer, written_at)
                         SELECT in_id, v_gen, t.idx, t.msg, in_writer, in_now
                           FROM unnest(in_body_idx, in_body_messages) AS t(idx, msg)
                          WHERE t.idx >= v_start
                         ON CONFLICT (run_id, generation, idx) DO NOTHING;
                         SELECT count(*) FILTER (WHERE b.message <> e.msg
                                                   AND b.written_at >= in_now - interval '5 minutes'),
                                array_agg(b.idx) FILTER (WHERE b.message <> e.msg
                                                   AND b.written_at < in_now - interval '5 minutes')
                           INTO v_live, v_orphans
                           FROM {body} b
                           JOIN unnest(in_body_idx, in_body_messages) AS e(idx, msg) ON e.idx = b.idx
                          WHERE b.run_id = in_id AND b.generation = v_gen
                            AND b.idx >= v_start AND b.writer <> in_writer;
                         IF v_live > 0 THEN
                             RAISE EXCEPTION 'a live attempt wrote a different body row of run %',
                                   in_id USING ERRCODE = 'AD004';
                         END IF;
                         EXIT WHEN v_orphans IS NULL;
                         IF v_pass = 1 THEN
                             RAISE EXCEPTION 'body generation % of run %: a collected slot is still occupied',
                                   v_gen, in_id USING ERRCODE = 'AD003';
                         END IF;
                         DELETE FROM {body}
                          WHERE run_id = in_id AND generation = v_gen
                            AND idx = ANY(v_orphans) AND writer <> in_writer;
                     END LOOP;
                 END IF;
             END IF;

             IF cardinality(in_blobs) > 0 THEN
                 INSERT INTO {run_blob} (run_id, digest)
                 SELECT DISTINCT in_id, d FROM unnest(in_blobs) AS d
                 ON CONFLICT (run_id, digest) DO NOTHING;
             END IF;

             UPDATE {runs} r
                SET status = in_status, state = in_state, wake_at = in_wake_at,
                    sched_at = {p}sched_at(in_status, in_wake_at, in_now),
                    version = r.version + 1, updated_at = in_now, last_write_key = in_write_key,
                    head = CASE WHEN v_head IS NULL THEN r.head ELSE v_head END,
                    head_version = CASE WHEN v_head IS NULL THEN r.head_version
                                        ELSE in_expected + 1 END
              WHERE r.id = in_id AND r.version = in_expected
          RETURNING r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at, r.version,
                    r.created_at, r.updated_at
               INTO id, agent, conversation_id, parent_id, status, wake_at, version, created_at,
                    updated_at;
             IF NOT FOUND THEN
                 -- The lock above makes this unreachable; if it ever is reached, the error rolls
                 -- back the body rows and blob references this call wrote, which a quiet
                 -- `conflict` answer would keep.
                 RAISE EXCEPTION 'run % moved under its own lock', in_id USING ERRCODE = 'AD003';
             END IF;

             IF in_has_body THEN
                 -- Superseded generations go after the update: a commit that lost named nothing.
                 -- Best effort: a failure here never fails the commit.
                 BEGIN
                     DELETE FROM {body}
                      WHERE run_id = in_id AND generation <> v_gen
                        AND written_at < in_now - interval '1 hour';
                 EXCEPTION WHEN OTHERS THEN
                     NULL;
                 END;
             END IF;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$"
    )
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
        self.migrate_with_floor(MIN_SERVER_VERSION_NUM).await?;
        // The queue path comes after the schema: it needs pgmq (refused when it is missing), then
        // makes its results table and queues and starts its consumers.
        #[cfg(feature = "pgmq")]
        if let Some(queue) = &self.queue {
            queue.prepare().await?;
        }
        Ok(())
    }

    async fn create_run(&self, new: NewRun) -> StoreResult<RunRecord> {
        let t = now();
        let wake_at = new.wake_at.map(truncate_ms);
        let parent = new.parent_id.map(|p| p.0);
        let (t, wake_at) = (sql_time(t), wake_at.map(sql_time));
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
        let record = client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .as_ref()
            .map(run_from_row)
            .transpose()?;
        if let Some(record) = &record {
            self.body_hints.learn(record);
        }
        Ok(record)
    }

    async fn load_head(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        // One statement: the head when it is current, the whole state otherwise. Never a body
        // row, which is the read win of the v5 view.
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.load_head)
            .await
            .map_err(classify)?;
        let record = client
            .query_opt(&stmt, &[&id.0])
            .await
            .map_err(classify)?
            .as_ref()
            .map(run_from_row)
            .transpose()?;
        if let Some(record) = &record {
            self.body_hints.learn(record);
        }
        Ok(record)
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
        let expected_i64 = to_i64(expected, "version")?;
        let RunUpdate {
            status,
            state,
            head,
            body,
            blobs,
            wake_at,
            write_key,
        } = update;
        let wake_at = wake_at.map(truncate_ms).map(sql_time);
        let now_sql = sql_time(t);
        let status_sql = status.as_str();
        let state_sql = storable(&state);
        let head_sql = head.as_ref().map(storable);
        let write_key = write_key.as_ref().map(|key| key.as_str());
        // The rows are bound as two parallel arrays; the function checks that an index is its
        // position, so a wrong one is refused there (`AD001`), not here. Only the rows after the
        // body length this store last saw for the run are sent (`from`, a hint: the function
        // computes the real start under the run's lock and answers `need_rows` when the hint was
        // too high), so a long run does not ship its whole transcript on every commit.
        let has_body = body.is_some();
        let rows_len = body.as_ref().map_or(0, |body| body.rows.len());
        let mut from = match &body {
            Some(body) if body.generation.is_none() => {
                self.body_hints.get(id.0).map_or(0, |len| len.min(rows_len))
            }
            _ => 0,
        };
        let generation = body.as_ref().and_then(|body| body.generation);
        let writer = body.as_ref().map(|body| body.writer);
        let digests: Vec<&str> = blobs.iter().map(BlobId::as_str).collect();
        let mut attempt = 0;
        let (row, outcome) = loop {
            let (idx, messages) = match &body {
                Some(body) => {
                    let idx = body.rows[from..]
                        .iter()
                        .map(|row| {
                            i32::try_from(row.idx).map_err(|_| {
                                StoreError::InvalidInput(format!(
                                    "body index {} exceeds i32::MAX",
                                    row.idx
                                ))
                            })
                        })
                        .collect::<StoreResult<Vec<i32>>>()?;
                    let messages: Vec<Value> = body.rows[from..]
                        .iter()
                        .map(|row| storable(&row.message).into_owned())
                        .collect();
                    (idx, messages)
                }
                None => (Vec::new(), Vec::new()),
            };
            let from_sql = i32::try_from(from).map_err(|_| {
                StoreError::InvalidInput("a transcript is longer than i32::MAX".into())
            })?;
            let params: &[&(dyn ToSql + Sync)] = &[
                &id.0,
                &expected_i64,
                &status_sql,
                state_sql.as_ref(),
                &wake_at,
                &now_sql,
                &write_key,
                &head_sql.as_ref().map(AsRef::as_ref),
                &has_body,
                &generation,
                &writer,
                &from_sql,
                &idx,
                &messages,
                &digests,
            ];
            #[cfg(feature = "pgmq")]
            if let Some(queue) = &self.queue {
                let args = queued::CommitArgs {
                    id: id.0,
                    expected: expected_i64,
                    status: status_sql.to_owned(),
                    state: state_sql.clone().into_owned(),
                    wake_at,
                    now: now_sql,
                    write_key: write_key.map(str::to_owned),
                    head_set: head_sql.is_some(),
                    head: head_sql
                        .as_ref()
                        .map_or(Value::Null, |h| h.clone().into_owned()),
                    has_body,
                    generation,
                    writer,
                    from: from_sql,
                    idx,
                    messages,
                    blobs: digests.iter().map(|d| (*d).to_owned()).collect(),
                };
                let args = serde_json::to_value(&args)
                    .map_err(|e| StoreError::InvalidInput(e.to_string()))?;
                let answer = queue.call(queued::Op::Commit, id, args).await;
                let row = match answer {
                    Ok(Ok(row)) => row,
                    Ok(Err(recorded)) => {
                        self.body_hints.forget(id.0);
                        return Err(self.recorded_commit_error(&recorded, id, expected).await?);
                    }
                    Err(err) => {
                        // The outcome is unknown (a timeout) or the queue failed: the hint may be
                        // wrong whichever it was.
                        self.body_hints.forget(id.0);
                        return Err(err);
                    }
                };
                let outcome: String = decode(&row, "outcome")?;
                if outcome == "need_rows" && attempt == 0 {
                    let actual: i64 = decode(&row, "actual")?;
                    from = usize::try_from(actual).unwrap_or(0).min(from);
                    attempt += 1;
                    continue;
                }
                break (row, outcome);
            }
            let result = {
                let mut client = self.conn().await?;
                let stmt = client
                    .prepare_cached(&self.sql.commit_run)
                    .await
                    .map_err(classify)?;
                client.query_one(&stmt, params).await
            };
            let row = match result {
                Ok(row) => row,
                Err(err) => {
                    self.body_hints.forget(id.0);
                    let call = Call {
                        run: id,
                        expected,
                        step: None,
                    };
                    return Err(match refused(err, call) {
                        Ok(refusal) => refusal,
                        Err(err) => self.commit_error(err, id).await?,
                    });
                }
            };
            let outcome: String = decode(&row, "outcome")?;
            if outcome == "need_rows" && attempt == 0 {
                // The hint was ahead of the run: send from the start the function named.
                let actual: i64 = decode(&row, "actual")?;
                from = usize::try_from(actual).unwrap_or(0).min(from);
                attempt += 1;
                continue;
            }
            break (row, outcome);
        };
        match outcome.as_str() {
            "ok" | "replayed" => {
                if has_body {
                    self.body_hints.set(id.0, rows_len);
                }
                run_metadata_from_row(&row)
            }
            "missing" => Err(StoreError::NotFound(id)),
            "conflict" => {
                self.body_hints.forget(id.0);
                let actual: i64 = decode(&row, "actual")?;
                Err(StoreError::Conflict {
                    run: id,
                    expected,
                    actual: u64::try_from(actual).unwrap_or(0),
                })
            }
            other => Err(StoreError::Corrupt(format!(
                "commit_run answered the unknown outcome {other:?}"
            ))),
        }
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
        #[cfg(feature = "pgmq")]
        if let Some(queue) = &self.queue {
            let args = queued::JournalArgs {
                run: run.0,
                seq,
                name: entry.name.clone(),
                ok: entry.ok,
                payload: payload.clone().into_owned(),
                signature: entry.signature.clone(),
                recorded_at,
            };
            let args =
                serde_json::to_value(&args).map_err(|e| StoreError::InvalidInput(e.to_string()))?;
            return match queue.call(queued::Op::Journal, run, args).await? {
                Ok(row) => entry_from_row(&row),
                Err(recorded) => {
                    let call = Call {
                        run,
                        expected: 0,
                        step: Some((entry.seq, entry.name.as_str())),
                    };
                    Err(self.recorded_write_error(&recorded, call))
                }
            };
        }
        let result = {
            let mut client = self.conn().await?;
            let stmt = client
                .prepare_cached(&self.sql.journal_put)
                .await
                .map_err(classify)?;
            client.query_one(&stmt, params).await
        };
        match result {
            Ok(row) => entry_from_row(&row),
            Err(err) => {
                let call = Call {
                    run,
                    expected: 0,
                    step: Some((entry.seq, entry.name.as_str())),
                };
                Err(match refused(err, call) {
                    Ok(refusal) => refusal,
                    Err(err) => self.map_write_err(err, run, "", None),
                })
            }
        }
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
        let row = client.query_one(&stmt, params).await.map_err(classify)?;
        decode(&row, "renewed")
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
        let row = client.query_one(&stmt, &[&id.0]).await.map_err(classify)?;
        opt_time(&row, "lease_until")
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
        let mut params: Vec<&(dyn ToSql + Sync)> = vec![
            &query.agent,
            &statuses,
            &updated_since,
            &after,
            &after_id,
            &limit,
            &scope,
        ];
        // The exact function takes no upper bound: one argument fewer.
        if let Some(upper) = &upper {
            params.push(upper);
        }
        let params = params.as_slice();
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
        let mut params: Vec<&(dyn ToSql + Sync)> =
            vec![&query.agent, &statuses, &updated_since, &scope];
        // The exact function takes no upper bound: one argument fewer.
        if let Some(upper) = &upper {
            params.push(upper);
        }
        let params = params.as_slice();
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
        let row = client
            .query_one(&stmt, &[&run.0, &id])
            .await
            .map_err(classify)?;
        decode(&row, "deleted")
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
        // The function returns them in claim order.
        rows.iter().map(push_from_row).collect()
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
            .query_one(&stmt, params)
            .await
            .map_err(|e| self.map_write_err(e, run, "", None))?;
        let outcome: String = decode(&row, "outcome")?;
        match outcome.as_str() {
            "ok" => push_from_row(&row),
            "missing" => Err(StoreError::NotFound(run)),
            "conflict" => {
                let actual: i64 = decode(&row, "actual")?;
                Err(StoreError::Conflict {
                    run,
                    expected: expected as u64,
                    actual: u64::try_from(actual).unwrap_or(0),
                })
            }
            other => Err(StoreError::Corrupt(format!(
                "push_commit answered the unknown outcome {other:?}"
            ))),
        }
    }

    async fn purge_finished(&self, agent: &str, before: Timestamp) -> StoreResult<u64> {
        // One call is one batch of finished runs and one of unreferenced blobs; the loop that
        // repeats it commits between batches, so it stays here (ADR 0082, decision 6).
        let mut total = 0;
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.purge)
            .await
            .map_err(classify)?;
        let before_sql = sql_time(before);
        loop {
            let row = client
                .query_one(&stmt, &[&agent, &before_sql, &PURGE_BATCH])
                .await
                .map_err(classify)?;
            let runs: i64 = decode(&row, "purged_runs")?;
            let blobs: i64 = decode(&row, "purged_blobs")?;
            total += u64::try_from(runs).unwrap_or(0);
            if runs < PURGE_BATCH && blobs < PURGE_BATCH {
                return Ok(total);
            }
        }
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
        let row = client
            .query_one(&stmt, &[&run.0, &keep_generation, &before])
            .await
            .map_err(classify)?;
        let gone: i64 = decode_at(&row, 0)?;
        Ok(u64::try_from(gone).unwrap_or(0))
    }

    fn keeps_blobs(&self) -> bool {
        true
    }

    async fn put_blob(&self, id: &BlobId, bytes: &[u8]) -> StoreResult<()> {
        // Idempotent: the function keeps the first bytes of a digest and computes the size itself.
        let created = sql_time(now());
        let params: &[&(dyn ToSql + Sync)] = &[&id.as_str(), &bytes, &created];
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
        let row = client
            .query_one(&stmt, &[&id.as_str()])
            .await
            .map_err(classify)?;
        decode(&row, "bytes")
    }

    async fn purge_blobs(&self, before: Timestamp) -> StoreResult<u64> {
        let mut client = self.conn().await?;
        self.sweep_blobs(&mut client, before).await
    }
}

impl PgStore {
    /// Delete unreferenced blobs older than `before`, a batch per call; returns how many.
    async fn sweep_blobs(&self, client: &mut Conn, before: Timestamp) -> StoreResult<u64> {
        let stmt = client
            .prepare_cached(&self.sql.purge_blobs)
            .await
            .map_err(classify)?;
        let before = sql_time(before);
        let mut total = 0;
        loop {
            let row = client
                .query_one(&stmt, &[&before, &PURGE_BATCH])
                .await
                .map_err(classify)?;
            let done: i64 = decode(&row, "purged")?;
            total += u64::try_from(done).unwrap_or(0);
            if done < PURGE_BATCH {
                return Ok(total);
            }
        }
    }

    /// The store's error for a refusal a queue consumer recorded: the same table as the direct
    /// path's `refused` and `map_write_err`, from the recorded SQLSTATE instead of the driver's
    /// error.
    #[cfg(feature = "pgmq")]
    fn recorded_write_error(&self, recorded: &queued::RecordedError, call: Call<'_>) -> StoreError {
        let internal = || StoreError::Backend {
            class: ErrorClass::Internal,
            source: format!("{}: {}", recorded.code, recorded.message).into(),
        };
        if let Some(state) = AdamSqlState::from_code(&recorded.code) {
            return refusal(state, &recorded.message, recorded.detail.as_deref(), call)
                .unwrap_or_else(internal);
        }
        self.map_write_code(
            &recorded.code,
            recorded.constraint.as_deref().unwrap_or_default(),
            call.run,
            "",
            None,
        )
        .unwrap_or_else(internal)
    }

    /// [`recorded_write_error`](Self::recorded_write_error) for a commit: a unique violation is the
    /// open-conversation index, and the run tells which conversation is busy.
    #[cfg(feature = "pgmq")]
    async fn recorded_commit_error(
        &self,
        recorded: &queued::RecordedError,
        id: RunId,
        expected: u64,
    ) -> StoreResult<StoreError> {
        let call = Call {
            run: id,
            expected,
            step: None,
        };
        if recorded.code == "23505" {
            let run = self.load_run(id).await?.ok_or(StoreError::NotFound(id))?;
            return Ok(self
                .map_write_code(
                    &recorded.code,
                    recorded.constraint.as_deref().unwrap_or_default(),
                    id,
                    &run.agent,
                    run.conversation_id.as_deref(),
                )
                .unwrap_or_else(|| self.recorded_write_error(recorded, call)));
        }
        Ok(self.recorded_write_error(recorded, call))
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
    fn the_statements_equal_the_version_14_fixture() {
        assert_eq!(
            SCHEMA_VERSION, 14,
            "a new version gets a fixture of its own"
        );
        let sql = Sql::new("adam_");
        assert!(
            sql.migrate.len() > 4,
            "the fixture must hold the whole migration"
        );
        let mut generated = String::from(
            "-- The schema version 14 that adam-store-postgres emits.\n\
             -- Regenerate with ADAM_WRITE_FIXTURE=1 cargo test -p adam-store-postgres --lib the_statements_equal_the_version_14_fixture\n",
        );
        generated.push_str(&sql.migrate.join(";\n\n"));
        generated.push_str(";\n");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/schema-v14.sql");
        if std::env::var_os("ADAM_WRITE_FIXTURE").is_some() {
            std::fs::write(path, &generated).expect("write the fixture");
        }
        let fixture = include_str!("../tests/fixtures/schema-v14.sql");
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
