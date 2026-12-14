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
/// * 15: `runs.replay_epoch` (ANR-1575, [ADR 0076](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0076-a-run-records-the-journal-epoch-it-started-on.md)),
///   the journal epoch a run started on, a virtual generated column read from the head, else the
///   state, and the function `<prefix>activity_epochs` that counts the open runs by it.
/// * 16: the claim function only (no table changes): a pinned claim also takes a run whose owner's
///   lease ran out, and makes the claimant the owner. A released run keeps its owner.
pub const SCHEMA_VERSION: i32 = 16;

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
/// The expression of `runs.replay_epoch`: the `epoch` member of the head, else of the state, `0`
/// for a run stored before the field existed. A member that is not an integer in `0..=u32::MAX`
/// counts as absent, so the column never raises on a row it reads. The nested `CASE` keeps the
/// cast from running on a value that is not a number.
///
/// Changing it is a version bump with `ALTER COLUMN replay_epoch SET EXPRESSION AS (..)`, like
/// [`SERVED_EXPRESSION`].
const REPLAY_EPOCH_EXPRESSION: &str = "COALESCE(\
    CASE WHEN jsonb_typeof(head -> 'epoch') = 'number' THEN \
        CASE WHEN (head -> 'epoch')::numeric BETWEEN 0 AND 4294967295 \
              AND (head -> 'epoch')::numeric = trunc((head -> 'epoch')::numeric) \
             THEN (head -> 'epoch')::numeric::bigint END END, \
    CASE WHEN jsonb_typeof(state -> 'epoch') = 'number' THEN \
        CASE WHEN (state -> 'epoch')::numeric BETWEEN 0 AND 4294967295 \
              AND (state -> 'epoch')::numeric = trunc((state -> 'epoch')::numeric) \
             THEN (state -> 'epoch')::numeric::bigint END END, \
    0)";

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

mod connection;
mod errors;
mod rows;
mod sql;
mod store_impl;

use self::connection::*;
use self::errors::*;
use self::rows::*;
use self::sql::*;

#[cfg(test)]
mod tests;
