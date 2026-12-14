//! SQLite implementation of [`adam_core::Store`].
//!
//! # One file, one process
//!
//! The store is a single SQLite file in WAL mode. It is meant for a test harness, a desktop or a
//! client application that has no database server, not for a deployment that splits a control
//! plane from its workers: a file holds **one process** (ADR 0053, decisions 2 and 3). [`open`]
//! takes an exclusive advisory lock on `<path>.lock` and refuses a second process with
//! [`StoreError::InvalidInput`]; the operating system releases the lock when the process dies, so
//! a restart can open the file at once. [`Store::migrate`] clears every lease it finds, because
//! the lock proves no other process is alive: the runs of a killed process are claimable at once.
//!
//! [`open`]: SqliteStore::open
//!
//! # Schema
//!
//! The tables are the PostgreSQL ones with SQLite types, prefixed `adam_` by default:
//! `<prefix>runs` (`state` and `head` as JSON text, timestamps as milliseconds since the epoch),
//! `<prefix>journal`, `<prefix>push`, `<prefix>blob`, `<prefix>run_blob`, `<prefix>body` and
//! `<prefix>meta` (the schema version). One open run per conversation is a partial unique index,
//! and a listing pages on `(updated_at, id)` with a keyset.
//!
//! A reader sees the **head** when it is current (`head_version = version`, or the state is the
//! tombstone) and the whole state otherwise (ADR 0055): `load_run`, `load_head`, `claim_due`,
//! `open_run_for_conversation` and `list_runs` answer that one document.
//!
//! # Concurrency
//!
//! Every call runs on a blocking thread ([`tokio::task::spawn_blocking`]) and takes the one
//! connection behind a mutex, so the async runtime never waits on the file and a process has one
//! writer. Each change is one `BEGIN IMMEDIATE` transaction; a commit that writes a head, body
//! rows or blob references does the version check, the rows and the compare-and-swap in that one
//! transaction. SQLite has no `FOR UPDATE SKIP LOCKED`, which a single process does not need.
//!
//! # Version
//!
//! [`SCHEMA_VERSION`] is written to `<prefix>meta`. A file stamped with a newer version is refused
//! with a clear error, so an old binary cannot silently read a newer schema.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use adam_core::store::{
    add_ttl, head_body, now, set_head_body, storable, storable_owned, truncate_ms,
};
use adam_core::time::Timestamp;
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, ConversationScope, JournalEntry, Lease, NewPushConfig,
    NewRun, PushProgress, PushRecord, PushState, RunHeader, RunId, RunQuery, RunRecord, RunStatus,
    RunUpdate, Store, StoreActivity, StoreError, StoreResult,
};
use adam_error::ErrorClass;
use async_trait::async_trait;
use jiff::Timestamp as JiffTimestamp;
use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, Row, TransactionBehavior, params_from_iter};
use serde_json::Value as Json;
use uuid::Uuid;

/// Current schema version written to the `<prefix>meta` table.
///
/// * 1: the first schema, the same tables as PostgreSQL's schema version 6 (runs with their head
///   and version, the journal, push configurations, blobs and their references, and the body).
/// * 2: `<prefix>journal.signature`, the runtime's signature of a journal entry ([ADR
///   0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md), decision 2), nullable so a
///   journal written before it replays as it is. SQLite has no `ADD COLUMN IF NOT EXISTS`, so a
///   file of an earlier version gets the column from an `ALTER TABLE` when it is missing; a fresh
///   file gets it from its `CREATE TABLE`.
/// * 3: `<prefix>runs.last_write_key`, the idempotency key of a run's last commit ([ADR
///   0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md),
///   K1), nullable. Added by `ALTER TABLE` to a fresh file as to an old one, so both end with the
///   same columns in the same order.
/// * 4: the rules move into the database ([ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md)
///   decision 8, [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
///   S1, S2): the view `<prefix>runs_served` and the triggers that set `sched_at`, refuse a
///   version that is not the next, collect superseded body generations, refuse a journal entry
///   of another name, a body slot a live attempt holds and a blob digest that is not hex. A file
///   of an earlier version gets them from the migration; no data changes.
/// * 5: `<prefix>runs.replay_epoch` (ANR-1575, [ADR 0076]), the journal epoch a run started on, a
///   virtual generated column read from the run's head and state, so the per-epoch counts of
///   [`Store::activity`] come from the schema and no write path can forget it. Added by `ALTER
///   TABLE` to a fresh file as to an old one; no data changes.
///
/// [ADR 0076]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0076-a-run-records-the-journal-epoch-it-started-on.md
pub const SCHEMA_VERSION: i32 = 5;

/// The expression of `<prefix>runs.replay_epoch`: the `epoch` member of the head, else of the state
/// (a run stored before the field existed has neither, and is epoch 0). An `epoch` that is not an
/// integer in `0..=u32::MAX` counts as absent, the rule of the in-memory store.
const REPLAY_EPOCH_EXPRESSION: &str = "COALESCE(\
    CASE WHEN json_type(head, '$.epoch') = 'integer' \
          AND json_extract(head, '$.epoch') BETWEEN 0 AND 4294967295 \
         THEN json_extract(head, '$.epoch') END, \
    CASE WHEN json_type(state, '$.epoch') = 'integer' \
          AND json_extract(state, '$.epoch') BETWEEN 0 AND 4294967295 \
         THEN json_extract(state, '$.epoch') END, \
    0)";

/// Statements the connection keeps prepared: about fifty a store, for a handful of prefixes.
const STATEMENT_CACHE: usize = 512;

/// A [`Store`] backed by one SQLite file.
#[derive(Clone)]
pub struct SqliteStore {
    inner: Arc<Inner>,
    sql: Arc<Sql>,
}

struct Inner {
    /// One connection (a `rusqlite::Connection` is `Send` and not `Sync`): locked on the runtime, awaited, and then
    /// moved owned into the blocking task (ADR 0101).
    conn: Arc<tokio::sync::Mutex<Connection>>,
    path: PathBuf,
    /// The counter [`SqliteStore::trace_statements`] set, if any. A blocking call hands it to the thread that runs the
    /// call (see [`TraceScope`]).
    trace: adam_cell::Cell<Option<Arc<AtomicU64>>>,
    /// The exclusive advisory lock on `<path>.lock`, held for the life of the store. The operating
    /// system releases it when the process exits, so a killed process never leaves it held.
    _lock: Option<File>,
}

impl fmt::Debug for SqliteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteStore")
            .field("path", &self.inner.path)
            .field("prefix", &self.sql.prefix)
            .finish_non_exhaustive()
    }
}

impl SqliteStore {
    /// Open the SQLite file at `path` (or `:memory:`), take the process lock and set the pragmas.
    ///
    /// A second process on the same file is refused with [`StoreError::InvalidInput`]. Call
    /// [`Store::migrate`] before first use.
    ///
    /// # Errors
    ///
    /// The path cannot be opened, another process holds its lock, or SQLite refuses a pragma.
    pub fn open(path: impl AsRef<Path>) -> StoreResult<Self> {
        let path = path.as_ref();
        let memory = path == Path::new(":memory:");
        let lock = if memory { None } else { Some(lock_file(path)?) };
        let conn = if memory {
            Connection::open_in_memory()
        } else {
            Connection::open(path)
        }
        .map_err(|e| {
            let what = format!("opening the SQLite database {}: {e}", path.display());
            opening_error(e, what)
        })?;
        // A foreign key is what deletes a run's journal, push configurations, body rows and blob
        // references with it, and what refuses a journal entry or push configuration of no run.
        // Every statement is prepared once: the cache holds all of them, for a few prefixes.
        conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")
            .map_err(|e| {
                let what = format!("setting the pragmas of {}: {e}", path.display());
                opening_error(e, what)
            })?;
        if !memory {
            conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")
                .map_err(|e| {
                    let what = format!("putting {} in WAL mode: {e}", path.display());
                    opening_error(e, what)
                })?;
        }
        Ok(Self {
            inner: Arc::new(Inner {
                conn: Arc::new(tokio::sync::Mutex::new(conn)),
                path: path.to_path_buf(),
                trace: adam_cell::Cell::new(None),
                _lock: lock,
            }),
            sql: Arc::new(Sql::new("adam_")),
        })
    }

    /// Use a different table-name prefix (default `adam_`), e.g. to host two isolated stores in one
    /// file. Only `[a-z0-9_]` is allowed, starting with a letter or underscore, at most 40
    /// characters.
    ///
    /// # Errors
    ///
    /// The prefix is not a valid identifier.
    pub fn with_table_prefix(self, prefix: &str) -> StoreResult<Self> {
        if !valid_prefix(prefix) {
            return Err(StoreError::InvalidInput(format!(
                "invalid table prefix {prefix:?}"
            )));
        }
        Ok(Self {
            inner: self.inner,
            sql: Arc::new(Sql::new(prefix)),
        })
    }

    /// The file this store opened (`:memory:` for an in-memory one).
    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Open a connection now, to learn whether the file answers.
    ///
    /// # Errors
    ///
    /// The connection is gone or SQLite refuses the probe.
    pub async fn ping(&self) -> StoreResult<()> {
        self.blocking(|conn, sql| {
            query_optional(conn, &sql.ping, &[], |row| {
                row.get::<_, i64>(0).map_err(classify)
            })?
            .map(|_| ())
            .ok_or_else(|| StoreError::internal(std::io::Error::other("SQLite answered no row")))
        })
        .await
    }

    /// Count every top-level statement the connection starts from now on into `counter`: the
    /// measurement of ADR 0094 (B1). A statement a trigger runs is not counted (SQLite marks its
    /// text with a leading `--`), and `BEGIN` and `COMMIT` are, as they are round trips of the
    /// other stores. Replaces an earlier counter.
    ///
    /// # Errors
    ///
    /// SQLite refuses the callback.
    pub async fn trace_statements(&self, counter: Arc<AtomicU64>) -> StoreResult<()> {
        self.inner.trace.set(Some(counter));
        #[allow(clippy::unit_arg)]
        // rusqlite 0.38's `trace_v2` returns `()`; `TraceResult` makes it a `Result`
        self.blocking(move |conn, _| {
            // The same `fn` pointer every time: it carries no state, so it is a `fn(TraceEvent)` for rusqlite 0.38 and
            // an `FnMut + Send + 'static` for 0.39 and later. The counter reaches it through `TraceScope`.
            conn.trace_v2(
                rusqlite::trace::TraceEventCodes::SQLITE_TRACE_STMT,
                Some(count_statement as fn(rusqlite::trace::TraceEvent<'_>)),
            )
            .into_result()
            .map_err(classify)
        })
        .await
    }

    /// Run `f` on the blocking pool, with the one connection locked.
    async fn blocking<T, F>(&self, f: F) -> StoreResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection, &Sql) -> StoreResult<T> + Send + 'static,
    {
        let inner = self.inner.clone();
        let sql = self.sql.clone();
        let mut conn = Arc::clone(&inner.conn).lock_owned().await;
        let counter = inner.trace.get();
        tokio::task::spawn_blocking(move || {
            let _scope = TraceScope::enter(counter);
            f(&mut conn, &sql)
        })
        .await
        .map_err(StoreError::internal)?
    }
}

/// What `Connection::trace_v2` returns: `()` in rusqlite 0.38, `Result<()>` from 0.39 on (verified 2026-12-01 in the
/// sources of 0.38.0 and 0.41.1). Both end as one `Result`, so the code compiles on every version the crate accepts.
trait TraceResult {
    fn into_result(self) -> rusqlite::Result<()>;
}

impl TraceResult for () {
    fn into_result(self) -> rusqlite::Result<()> {
        Ok(())
    }
}

impl TraceResult for rusqlite::Result<()> {
    fn into_result(self) -> rusqlite::Result<()> {
        self
    }
}

thread_local! {
    /// The counter of the blocking call this thread is running (ADR 0101: a `thread_local`, no lock).
    static TRACE_COUNTER: RefCell<Option<Arc<AtomicU64>>> = const { RefCell::new(None) };
}

/// Makes the store's counter the thread's for the length of one blocking call.
///
/// rusqlite 0.38 takes a `fn` pointer for the trace callback, so the callback cannot capture the counter, and a
/// statement event does not name its connection. SQLite runs the callback on the thread that steps the statement, and
/// a store runs a call's statements on one blocking thread with its one connection locked, so the thread's counter is
/// the counter of the store that is running the call: another store in the process never counts into it.
struct TraceScope(Option<Arc<AtomicU64>>);

impl TraceScope {
    fn enter(counter: Option<Arc<AtomicU64>>) -> Self {
        Self(TRACE_COUNTER.with(|slot| slot.replace(counter)))
    }
}

impl Drop for TraceScope {
    fn drop(&mut self) {
        TRACE_COUNTER.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

/// The trace callback: counts a top-level statement into the thread's counter.
fn count_statement(event: rusqlite::trace::TraceEvent<'_>) {
    if let rusqlite::trace::TraceEvent::Stmt(_, text) = event
        && !text.starts_with("--")
    {
        TRACE_COUNTER.with(|slot| {
            if let Some(counter) = slot.borrow().as_ref() {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        });
    }
}

fn valid_prefix(prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.len() <= 40
        && prefix
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !prefix.starts_with(|c: char| c.is_ascii_digit())
}

/// The lock path of a database file: `<path>.lock`, named after the file's **real** path when it
/// can be resolved, so two names for one file (a symlink, `..`, a relative and an absolute path)
/// take one lock. The file may not exist yet: the parent directory is resolved then.
fn lock_path(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).or_else(|_| {
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        std::fs::canonicalize(parent).map(|parent| match path.file_name() {
            Some(name) => parent.join(name),
            None => parent,
        })
    });
    let base = resolved.unwrap_or_else(|_| path.to_path_buf());
    let mut lock = base.as_os_str().to_os_string();
    lock.push(".lock");
    PathBuf::from(lock)
}

/// The error of opening a file or setting its pragmas: a file that is not a database is a
/// **corrupt** store (`Corrupt`, exit 70), not a configuration mistake (exit 78); every other
/// refusal is the path or a pragma the process cannot use (`InvalidInput`).
fn opening_error(err: rusqlite::Error, what: String) -> StoreError {
    match classify(err) {
        StoreError::Backend {
            class: ErrorClass::Corrupt,
            ..
        } => StoreError::Corrupt(what),
        _ => StoreError::InvalidInput(what),
    }
}

/// Take an exclusive advisory lock on `<path>.lock`, or say who holds it.
fn lock_file(path: &Path) -> StoreResult<File> {
    let lock = lock_path(path);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock)
        .map_err(|e| {
            StoreError::InvalidInput(format!("opening the lock file {}: {e}", lock.display()))
        })?;
    match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
            Err(StoreError::InvalidInput(format!(
                "the SQLite database {} is already open by another process: one process per file \
                 (its lock {} is held)",
                path.display(),
                lock.display()
            )))
        }
        Err(e) => Err(StoreError::InvalidInput(format!(
            "locking {}: {e}",
            lock.display()
        ))),
    }
}

/// The SQL text of one store: the table names baked in, every statement built **once** (here) and
/// prepared once per connection (`prepare_cached`, ADR 0094 L2).
struct Sql {
    prefix: String,
    meta: String,
    runs: String,
    journal: String,
    push: String,
    blob: String,
    run_blob: String,
    body: String,
    served: String,
    open_conversation_index: String,
    // The statements. One name per store operation; a few operations have a second statement for
    // the path where the first one answered nothing.
    ping: String,
    create_run: String,
    load_run: String,
    run_header: String,
    open_run: String,
    commit_run: String,
    commit_context: String,
    commit_state: String,
    conversation_of: String,
    run_exists: String,
    body_put: String,
    run_blob_put: String,
    journal_get: String,
    journal_put: String,
    journal_list: String,
    /// Indexed by `variant & 2` (one agent) and `variant & 1` (no busy runs), see `claim_due`.
    claim_due: [String; 4],
    renew_lease: String,
    release_lease: String,
    release_worker: String,
    lease_until: String,
    list_exact: String,
    list_prefix: String,
    count_exact: String,
    count_prefix: String,
    /// The list of agents, then one agent ([`agent_match`]).
    activity: [String; 2],
    /// Open runs by replay epoch, for the same two agent shapes as `activity`.
    activity_epochs: [String; 2],
    push_put: String,
    push_list: String,
    push_delete: String,
    /// The list of agents, then one agent ([`agent_match`]).
    push_claim: [String; 2],
    push_commit: String,
    push_version: String,
    purge_runs: String,
    sweep_blobs: String,
    body_list: String,
    gc_body: String,
    put_blob: String,
    blob_stored: String,
    get_blob: String,
}

/// The served document: the head when it is current (`head_version = version`, or the state is
/// the tombstone) and the whole state otherwise (ADR 0055). The view and the claim's `RETURNING`
/// are the two places that say it.
const SERVED_STATE: &str = "CASE WHEN json_type(head) = 'object' \
        AND (head_version = version OR state = 'null') THEN head ELSE state END";

/// The columns of a run without its state.
const METADATA: &str =
    "id, agent, conversation_id, parent_id, status, wake_at, version, created_at, updated_at";

/// The agents argument of a claim or of the activity: the bare name when there is one agent
/// (`agent = ?`, statement `[1]`), the JSON array otherwise (`json_each`, statement `[0]`). The
/// planner cannot see a single agent through `json_each`, and then reads and sorts every due row
/// where the index already has them in order.
fn agent_match(agents: &[String]) -> StoreResult<(usize, String)> {
    match agents {
        [one] => Ok((1, one.clone())),
        many => Ok((
            0,
            serde_json::to_string(many).map_err(StoreError::internal)?,
        )),
    }
}

const PUSH_COLUMNS: &str = "run_id, id, agent, owner, config, cursor, state, attempts, last_error, \
    next_attempt_at, version, created_at, updated_at";

const JOURNAL_COLUMNS: &str = "seq, name, ok, payload, signature, recorded_at";

/// The filters a listing and a count share: a status list, a lower bound on `updated_at` and the
/// keyset position. A parameter that is NULL filters nothing.
const RUN_FILTERS: &str = "(?3 IS NULL OR status IN (SELECT value FROM json_each(?3)))
       AND (?4 IS NULL OR updated_at >= ?4)";
const RUN_AFTER: &str = "AND (?5 IS NULL OR updated_at < ?5 OR (updated_at = ?5 AND id < ?6))";
const SCOPE_EXACT: &str = "conversation_id = ?2";
/// Every conversation id that starts with `?2`: the range keeps the index, the `substr` the
/// exactness. `char(1114111)` is U+10FFFF, above every text that starts with the prefix.
const SCOPE_PREFIX: &str = "conversation_id >= ?2 AND conversation_id < ?2 || char(1114111)
       AND substr(conversation_id, 1, length(?2)) = ?2";

impl Sql {
    fn new(prefix: &str) -> Self {
        let p = prefix;
        let runs = format!("{p}runs");
        let journal = format!("{p}journal");
        let push = format!("{p}push");
        let blob = format!("{p}blob");
        let run_blob = format!("{p}run_blob");
        let body = format!("{p}body");
        let served = format!("{p}runs_served");
        let state_columns = "id, agent, conversation_id, parent_id, status, state, wake_at, version, \
                             created_at, updated_at";
        let list = |scope: &str| {
            format!(
                "SELECT {state_columns} FROM {served}
                  WHERE agent = ?1 AND {scope} AND {RUN_FILTERS} {RUN_AFTER}
                  ORDER BY updated_at DESC, id DESC LIMIT ?7"
            )
        };
        let count = |scope: &str| {
            format!("SELECT count(*) FROM {runs} WHERE agent = ?1 AND {scope} AND {RUN_FILTERS}")
        };
        Self {
            prefix: prefix.to_owned(),
            meta: format!("{p}meta"),
            open_conversation_index: format!("{p}runs_open_conversation"),
            ping: "SELECT 1".to_owned(),
            create_run: format!(
                "INSERT INTO {runs} (id, agent, conversation_id, parent_id, status, state, wake_at,
                                     version, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?8)
                 RETURNING {METADATA}"
            ),
            load_run: format!("SELECT {state_columns} FROM {served} WHERE id = ?1"),
            run_header: format!("SELECT {METADATA}, lease_until FROM {runs} WHERE id = ?1"),
            open_run: format!(
                "SELECT {state_columns} FROM {served}
                  WHERE agent = ?1 AND conversation_id = ?2 AND status IN ('runnable', 'parked')"
            ),
            // The compare-and-swap is the `WHERE`; a miss is told apart by `commit_state`. The
            // triggers set `sched_at`, collect the superseded body generations and refuse a
            // version that is not the next one.
            commit_run: format!(
                "UPDATE {runs}
                    SET status = ?1, state = ?2, wake_at = ?3, version = version + 1,
                        updated_at = ?4, last_write_key = ?5,
                        head = COALESCE(?6, head),
                        head_version = CASE WHEN ?6 IS NULL THEN head_version ELSE ?8 + 1 END
                  WHERE id = ?7 AND version = ?8
                 RETURNING {METADATA}"
            ),
            commit_context: format!(
                "SELECT head, head_version FROM {runs} WHERE id = ?1 AND version = ?2"
            ),
            commit_state: format!("SELECT {METADATA}, last_write_key FROM {runs} WHERE id = ?1"),
            run_exists: format!("SELECT 1 FROM {runs} WHERE id = ?1"),
            conversation_of: format!("SELECT agent, conversation_id FROM {runs} WHERE id = ?1"),
            // The rows of one body write, in one statement: a free slot is written, one the same
            // writer or the same message holds is kept, one an older attempt left (the slot trigger
            // lets only that case through) is taken over.
            body_put: format!(
                "INSERT INTO {body} (run_id, generation, idx, message, writer, written_at)
                 SELECT ?1, ?2, j.key + ?6, j.value, ?3, ?4 FROM json_each(?5) j WHERE true
                 ON CONFLICT (run_id, generation, idx) DO UPDATE
                    SET message = excluded.message, writer = excluded.writer,
                        written_at = excluded.written_at
                  WHERE {body}.writer <> excluded.writer AND {body}.message <> excluded.message"
            ),
            run_blob_put: format!(
                "INSERT INTO {run_blob} (run_id, digest)
                 SELECT ?1, j.value FROM json_each(?2) j WHERE true
                 ON CONFLICT (run_id, digest) DO NOTHING"
            ),
            journal_get: format!(
                "SELECT {JOURNAL_COLUMNS} FROM {journal} WHERE run_id = ?1 AND seq = ?2"
            ),
            // The trigger refuses another name at a taken position; the same name answers the
            // stored entry (a no-op update, so that `RETURNING` has a row).
            journal_put: format!(
                "INSERT INTO {journal} (run_id, seq, name, ok, payload, signature, recorded_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (run_id, seq) DO UPDATE SET name = name
                 RETURNING {JOURNAL_COLUMNS}"
            ),
            journal_list: format!(
                "SELECT {JOURNAL_COLUMNS} FROM {journal} WHERE run_id = ?1 ORDER BY seq"
            ),
            // One statement: the candidates are chosen, leased and returned together. `?3` is 1
            // for a pinned claim (a run with an owner goes to its owner only, unless the owner's
            // lease ran out: then any pinned claimant adopts it; the claim sets the owner), 0
            // otherwise.
            claim_due: std::array::from_fn(|variant| {
                let (one, no_busy) = (variant & 2 != 0, variant & 1 != 0);
                let agent = if one {
                    "agent = ?4"
                } else {
                    "agent IN (SELECT value FROM json_each(?4))"
                };
                let busy = if no_busy {
                    ""
                } else {
                    "AND id NOT IN (SELECT value FROM json_each(?6))"
                };
                format!(
                    "UPDATE {runs}
                        SET lease_owner = ?1, lease_until = ?2,
                            owner = CASE WHEN ?3 = 1 THEN ?1 ELSE owner END
                      WHERE id IN (
                            SELECT id FROM {runs}
                             WHERE {agent}
                               AND sched_at IS NOT NULL AND sched_at <= ?5
                               AND (lease_until IS NULL OR lease_until <= ?5)
                               AND (?3 = 0 OR owner IS NULL OR owner = ?1 OR lease_until IS NOT NULL)
                               {busy}
                             ORDER BY sched_at, id LIMIT ?7)
                     RETURNING id, agent, conversation_id, parent_id, status,
                               {SERVED_STATE} AS state, wake_at, version, created_at, updated_at,
                               sched_at"
                )
            }),
            renew_lease: format!(
                "UPDATE {runs} SET lease_until = ?1
                  WHERE id = ?2 AND lease_owner = ?3 AND lease_until > ?4"
            ),
            release_lease: format!(
                "UPDATE {runs} SET lease_owner = NULL, lease_until = NULL
                  WHERE id = ?1 AND lease_owner = ?2"
            ),
            // The owner is not touched: a released pinned run comes back only to the same worker.
            release_worker: format!(
                "UPDATE {runs} SET lease_owner = NULL, lease_until = NULL WHERE lease_owner = ?1"
            ),
            lease_until: format!("SELECT lease_until FROM {runs} WHERE id = ?1"),
            list_exact: list(SCOPE_EXACT),
            list_prefix: list(SCOPE_PREFIX),
            count_exact: count(SCOPE_EXACT),
            count_prefix: count(SCOPE_PREFIX),
            activity: [false, true].map(|one| {
                let agent = if one {
                    "agent = ?2"
                } else {
                    "agent IN (SELECT value FROM json_each(?2))"
                };
                format!(
                    "SELECT coalesce(sum(lease_until > ?1), 0) AS busy,
                            min(CASE WHEN lease_until IS NULL OR lease_until <= ?1
                                     THEN sched_at END) AS next_due_at
                       FROM {runs}
                      WHERE sched_at IS NOT NULL AND {agent}"
                )
            }),
            activity_epochs: [false, true].map(|one| {
                let agent = if one {
                    "agent = ?1"
                } else {
                    "agent IN (SELECT value FROM json_each(?1))"
                };
                format!(
                    "SELECT replay_epoch AS epoch, count(*) AS runs
                       FROM {runs}
                      WHERE status IN ('runnable', 'parked') AND {agent}
                      GROUP BY replay_epoch ORDER BY replay_epoch"
                )
            }),
            // The foreign key refuses a configuration of no run.
            push_put: format!(
                "INSERT INTO {push} (run_id, id, agent, owner, config, cursor, state, attempts,
                                     last_error, next_attempt_at, version, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'active', 0, NULL, ?7, 1, ?7, ?7)
                 ON CONFLICT (run_id, id) DO UPDATE
                    SET agent = excluded.agent, owner = excluded.owner,
                        config = excluded.config, cursor = excluded.cursor,
                        state = 'active', attempts = 0, last_error = NULL,
                        next_attempt_at = excluded.next_attempt_at,
                        lease_owner = NULL, lease_until = NULL,
                        version = {push}.version + 1, updated_at = excluded.updated_at
                 RETURNING {PUSH_COLUMNS}"
            ),
            push_list: format!("SELECT {PUSH_COLUMNS} FROM {push} WHERE run_id = ?1 ORDER BY id"),
            push_delete: format!("DELETE FROM {push} WHERE run_id = ?1 AND id = ?2"),
            push_claim: [false, true].map(|one| {
                let agent = if one {
                    "agent = ?3"
                } else {
                    "agent IN (SELECT value FROM json_each(?3))"
                };
                format!(
                    "UPDATE {push} SET lease_owner = ?1, lease_until = ?2
                      WHERE (run_id, id) IN (
                            SELECT run_id, id FROM {push}
                             WHERE {agent} AND state = 'active'
                               AND next_attempt_at <= ?4
                               AND (lease_until IS NULL OR lease_until <= ?4)
                             ORDER BY next_attempt_at, run_id, id LIMIT ?5)
                     RETURNING {PUSH_COLUMNS}"
                )
            }),
            push_commit: format!(
                "UPDATE {push} SET state = ?1, cursor = ?2, attempts = ?3, last_error = ?4,
                                  next_attempt_at = ?5, version = version + 1, updated_at = ?6,
                                  lease_owner = NULL, lease_until = NULL
                  WHERE run_id = ?7 AND id = ?8 AND version = ?9
                 RETURNING {PUSH_COLUMNS}"
            ),
            push_version: format!("SELECT version FROM {push} WHERE run_id = ?1 AND id = ?2"),
            purge_runs: format!(
                "DELETE FROM {runs}
                  WHERE agent = ?1 AND status IN ('done', 'failed') AND updated_at < ?2"
            ),
            sweep_blobs: format!(
                "DELETE FROM {blob}
                  WHERE created_at < ?1 AND digest NOT IN (SELECT digest FROM {run_blob})"
            ),
            body_list: format!(
                "SELECT idx, message FROM {body} WHERE run_id = ?1 AND generation = ?2 ORDER BY idx"
            ),
            gc_body: format!(
                "DELETE FROM {body} WHERE run_id = ?1 AND generation <> ?2 AND written_at < ?3
                   AND generation IS NOT (SELECT json_extract(head, '$.body.generation')
                                           FROM {runs} WHERE id = ?1 AND json_valid(head))"
            ),
            put_blob: format!(
                "INSERT INTO {blob} (digest, bytes, size, created_at)
                 VALUES (?1, ?2, length(?2), ?3) ON CONFLICT (digest) DO NOTHING"
            ),
            blob_stored: format!("SELECT 1 FROM {blob} WHERE digest = ?1"),
            get_blob: format!("SELECT bytes FROM {blob} WHERE digest = ?1"),
            runs,
            journal,
            push,
            blob,
            run_blob,
            body,
            served,
        }
    }

    /// The tables, idempotent. `foreign_keys` is on, so the references are enforced.
    fn table_statements(&self) -> Vec<String> {
        let Self {
            meta,
            runs,
            journal,
            push,
            blob,
            run_blob,
            body,
            open_conversation_index,
            ..
        } = self;
        let statuses = "'runnable', 'parked', 'done', 'failed'";
        vec![
            format!(
                "CREATE TABLE IF NOT EXISTS {meta} (key TEXT PRIMARY KEY, value TEXT NOT NULL)"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {runs} (
                    id              TEXT    NOT NULL,
                    agent           TEXT    NOT NULL,
                    conversation_id TEXT,
                    parent_id       TEXT,
                    status          TEXT    NOT NULL CHECK (status IN ({statuses})),
                    state           TEXT    NOT NULL,
                    wake_at         INTEGER,
                    sched_at        INTEGER,
                    version         INTEGER NOT NULL CHECK (version > 0),
                    lease_owner     TEXT,
                    lease_until     INTEGER,
                    owner           TEXT,
                    head            TEXT,
                    head_version    INTEGER,
                    created_at      INTEGER NOT NULL,
                    updated_at      INTEGER NOT NULL,
                    PRIMARY KEY (id)
                )"
            ),
            format!(
                "CREATE UNIQUE INDEX IF NOT EXISTS {open_conversation_index}
                 ON {runs} (agent, conversation_id)
                 WHERE conversation_id IS NOT NULL AND status IN ('runnable', 'parked')"
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {runs}_due ON {runs} (agent, sched_at, id)
                 WHERE sched_at IS NOT NULL"
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {runs}_finished ON {runs} (agent, updated_at)
                 WHERE status IN ('done', 'failed')"
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {runs}_parent ON {runs} (parent_id)
                 WHERE parent_id IS NOT NULL"
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {runs}_list
                 ON {runs} (agent, conversation_id, updated_at DESC, id DESC)
                 WHERE conversation_id IS NOT NULL"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {journal} (
                    run_id      TEXT    NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    seq         INTEGER NOT NULL CHECK (seq >= 0),
                    name        TEXT    NOT NULL,
                    ok          INTEGER NOT NULL CHECK (ok IN (0, 1)),
                    payload     TEXT    NOT NULL,
                    recorded_at INTEGER NOT NULL,
                    signature   TEXT,
                    PRIMARY KEY (run_id, seq)
                )"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {push} (
                    run_id          TEXT    NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    id              TEXT    NOT NULL,
                    agent           TEXT    NOT NULL,
                    owner           TEXT    NOT NULL,
                    config          TEXT    NOT NULL,
                    cursor          TEXT    NOT NULL,
                    state           TEXT    NOT NULL CHECK (state IN ('active', 'done', 'gave_up')),
                    attempts        INTEGER NOT NULL CHECK (attempts >= 0),
                    last_error      TEXT,
                    next_attempt_at INTEGER NOT NULL,
                    version         INTEGER NOT NULL CHECK (version > 0),
                    lease_owner     TEXT,
                    lease_until     INTEGER,
                    created_at      INTEGER NOT NULL,
                    updated_at      INTEGER NOT NULL,
                    PRIMARY KEY (run_id, id)
                )"
            ),
            format!(
                "CREATE INDEX IF NOT EXISTS {push}_due
                 ON {push} (agent, next_attempt_at, run_id, id) WHERE state = 'active'"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {blob} (
                    digest      TEXT    NOT NULL,
                    bytes       BLOB    NOT NULL,
                    size        INTEGER NOT NULL CHECK (size = length(bytes)),
                    created_at  INTEGER NOT NULL,
                    PRIMARY KEY (digest),
                    CHECK (length(digest) = 64)
                )"
            ),
            format!("CREATE INDEX IF NOT EXISTS {blob}_gc ON {blob} (created_at)"),
            format!(
                "CREATE TABLE IF NOT EXISTS {run_blob} (
                    run_id  TEXT NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    digest  TEXT NOT NULL,
                    PRIMARY KEY (run_id, digest)
                )"
            ),
            format!("CREATE INDEX IF NOT EXISTS {run_blob}_digest ON {run_blob} (digest)"),
            format!(
                "CREATE TABLE IF NOT EXISTS {body} (
                    run_id      TEXT    NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    generation  TEXT    NOT NULL,
                    idx         INTEGER NOT NULL CHECK (idx >= 0),
                    message     TEXT    NOT NULL,
                    writer      TEXT    NOT NULL,
                    written_at  INTEGER NOT NULL,
                    PRIMARY KEY (run_id, generation, idx)
                )"
            ),
            format!("CREATE INDEX IF NOT EXISTS {body}_written ON {body} (written_at)"),
        ]
    }

    /// The rules the database holds (schema version 4, ADR 0082 decision 8 and ADR 0094): the
    /// served view and the triggers. Dropped and created again whole by a migration, so a change
    /// to one is a version bump. A trigger refuses with `RAISE(ABORT, 'adam:<code>')`, which
    /// [`rule`] reads back.
    fn rule_statements(&self) -> Vec<String> {
        let Self {
            runs,
            journal,
            blob,
            body,
            served,
            ..
        } = self;
        // `sched_at`: when a run is next due, from its status, wake time and update time (the
        // caller's clock, never the database's): the core's `sched_at` function.
        let sched = format!(
            "UPDATE {runs}
                SET sched_at = CASE NEW.status
                                 WHEN 'runnable' THEN COALESCE(NEW.wake_at, NEW.updated_at)
                                 WHEN 'parked' THEN NEW.wake_at END
              WHERE id = NEW.id;"
        );
        let mut statements = Vec::new();
        for (kind, name) in [
            ("VIEW", served),
            ("TRIGGER", &format!("{runs}_sched_insert")),
            ("TRIGGER", &format!("{runs}_sched_update")),
            ("TRIGGER", &format!("{runs}_version_step")),
            ("TRIGGER", &format!("{runs}_gc_body")),
            ("TRIGGER", &format!("{journal}_determinism")),
            ("TRIGGER", &format!("{body}_slot")),
            ("TRIGGER", &format!("{blob}_digest")),
        ] {
            statements.push(format!("DROP {kind} IF EXISTS {name}"));
        }
        statements.extend([
            format!(
                "CREATE VIEW {served} AS
                 SELECT id, agent, conversation_id, parent_id, status, {SERVED_STATE} AS state,
                        wake_at, sched_at, version, created_at, updated_at, lease_owner,
                        lease_until, owner
                   FROM {runs}"
            ),
            format!(
                "CREATE TRIGGER {runs}_sched_insert AFTER INSERT ON {runs}
                 BEGIN {sched} END"
            ),
            format!(
                "CREATE TRIGGER {runs}_sched_update AFTER UPDATE OF status, wake_at, updated_at ON {runs}
                 BEGIN {sched} END"
            ),
            // Versions form 1, 2, 3 without a gap and never go back.
            format!(
                "CREATE TRIGGER {runs}_version_step BEFORE UPDATE OF version ON {runs}
                 WHEN NEW.version <> OLD.version + 1
                 BEGIN SELECT RAISE(ABORT, 'adam:version_step'); END"
            ),
            // A superseded body generation, written before the commit's time less an hour, goes
            // with the commit that moves the head to a newer one (the generation the head names
            // is never collected here).
            format!(
                "CREATE TRIGGER {runs}_gc_body AFTER UPDATE OF head_version ON {runs}
                 WHEN NEW.head_version IS NOT OLD.head_version AND json_valid(NEW.head)
                      AND json_type(NEW.head, '$.body.generation') = 'text'
                 BEGIN
                   DELETE FROM {body}
                    WHERE run_id = NEW.id
                      AND generation <> json_extract(NEW.head, '$.body.generation')
                      AND written_at < NEW.updated_at - 3600000;
                 END"
            ),
            // The journal is deterministic: a position holds one name for ever.
            format!(
                "CREATE TRIGGER {journal}_determinism BEFORE INSERT ON {journal}
                 WHEN EXISTS (SELECT 1 FROM {journal} j
                               WHERE j.run_id = NEW.run_id AND j.seq = NEW.seq AND j.name <> NEW.name)
                 BEGIN SELECT RAISE(ABORT, 'adam:nondeterminism'); END"
            ),
            // A body slot a live attempt holds with another message is not taken: older than five
            // minutes (the caller's clock) it is an attempt that died, and the insert takes it over.
            format!(
                "CREATE TRIGGER {body}_slot BEFORE INSERT ON {body}
                 WHEN EXISTS (SELECT 1 FROM {body} b
                               WHERE b.run_id = NEW.run_id AND b.generation = NEW.generation
                                 AND b.idx = NEW.idx AND b.writer <> NEW.writer
                                 AND b.message <> NEW.message
                                 AND b.written_at >= NEW.written_at - 300000)
                 BEGIN SELECT RAISE(ABORT, 'adam:body_conflict'); END"
            ),
            // A digest is lower-case hex (the length is a `CHECK`).
            format!(
                "CREATE TRIGGER {blob}_digest BEFORE INSERT ON {blob}
                 WHEN NEW.digest GLOB '*[^0-9a-f]*'
                 BEGIN SELECT RAISE(ABORT, 'adam:blob_digest'); END"
            ),
        ]);
        statements
    }
}

// ---------------------------------------------------------------------------------------------
// The Store implementation: bind, call, map
// ---------------------------------------------------------------------------------------------

#[async_trait]
impl Store for SqliteStore {
    async fn migrate(&self) -> StoreResult<()> {
        let path = self.inner.path.clone();
        self.blocking(move |conn, sql| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(classify)?;
            tx.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {} (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
                sql.meta
            ))
            .map_err(classify)?;
            let stored: Option<String> = query_optional(
                &tx,
                &format!(
                    "SELECT value FROM {} WHERE key = 'schema_version'",
                    sql.meta
                ),
                &[],
                |row| row.get(0).map_err(classify),
            )?;
            let stored = stored
                .map(|value| {
                    value.parse::<i32>().map_err(|_| {
                        StoreError::Corrupt(format!("schema_version {value:?} is not an integer"))
                    })
                })
                .transpose()?;
            if let Some(version) = stored
                && version > SCHEMA_VERSION
            {
                return Err(StoreError::InvalidInput(format!(
                    "the SQLite database {} has schema version {version}, newer than this \
                     binary's {SCHEMA_VERSION}: upgrade the binary, or start the release that \
                     migrated the file",
                    path.display()
                )));
            }
            for statement in sql.table_statements() {
                tx.execute_batch(&statement).map_err(classify)?;
            }
            // Schema version 2 (ADR 0068): a journal entry's signature. SQLite has no `ADD COLUMN
            // IF NOT EXISTS`, and a file of an earlier version has the table without the column (a
            // fresh one gets it from its `CREATE TABLE`, **last**, because `ADD COLUMN` appends:
            // both end with the same columns in the same order), so the column is asked for and
            // added only when it is missing.
            if !has_column(&tx, &sql.journal, "signature")? {
                tx.execute_batch(&format!(
                    "ALTER TABLE {} ADD COLUMN signature TEXT",
                    sql.journal
                ))
                .map_err(classify)?;
            }
            // Schema version 3 (ADR 0094, K1): the key of a run's last commit.
            if !has_column(&tx, &sql.runs, "last_write_key")? {
                tx.execute_batch(&format!(
                    "ALTER TABLE {} ADD COLUMN last_write_key TEXT",
                    sql.runs
                ))
                .map_err(classify)?;
            }
            // Schema version 5 (ANR-1575): the replay epoch, a virtual generated column (SQLite
            // allows `ADD COLUMN` for a virtual one only), after `last_write_key`.
            if !has_column(&tx, &sql.runs, "replay_epoch")? {
                tx.execute_batch(&format!(
                    "ALTER TABLE {} ADD COLUMN replay_epoch INTEGER \
                     GENERATED ALWAYS AS ({REPLAY_EPOCH_EXPRESSION}) VIRTUAL",
                    sql.runs
                ))
                .map_err(classify)?;
            }
            // Schema version 4 (ADR 0094 S1, S2): the view and the triggers, created again whole
            // by a file of an earlier version (a start on a current file runs no DDL for them).
            if stored.is_none_or(|version| version < SCHEMA_VERSION) {
                for statement in sql.rule_statements() {
                    tx.execute_batch(&statement).map_err(classify)?;
                }
            }
            tx.execute(
                &format!(
                    "INSERT INTO {} (key, value) VALUES ('schema_version', ?1)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    sql.meta
                ),
                [SCHEMA_VERSION.to_string()],
            )
            .map_err(classify)?;
            // The file lock proves no other process is alive: every lease it finds belongs to a
            // predecessor that died, so its runs are claimable at once.
            tx.execute(
                &format!(
                    "UPDATE {} SET lease_owner = NULL, lease_until = NULL
                      WHERE lease_until IS NOT NULL",
                    sql.runs
                ),
                [],
            )
            .map_err(classify)?;
            tx.commit().map_err(classify)
        })
        .await
    }

    async fn create_run(&self, new: NewRun) -> StoreResult<RunRecord> {
        let t = now();
        let wake_at = new.wake_at.map(truncate_ms);
        let state = json_text_owned(new.state.clone())?;
        self.blocking(move |conn, sql| {
            let params = [
                Value::Text(new.id.to_string()),
                Value::Text(new.agent.clone()),
                opt_text(new.conversation_id.as_deref()),
                opt_text(new.parent_id.map(|id| id.to_string()).as_deref()),
                Value::Text(new.status.as_str().to_owned()),
                Value::Text(state),
                opt_integer(wake_at.map(to_ms)),
                Value::Integer(to_ms(t)),
            ];
            match query_optional(conn, &sql.create_run, &params, metadata_from_row) {
                Ok(Some(record)) => Ok(record),
                Ok(None) => Err(StoreError::Corrupt(format!(
                    "run {} was inserted and not returned",
                    new.id
                ))),
                Err(Failed::Driver(e)) if primary_key_violation(&e) => {
                    Err(StoreError::AlreadyExists(new.id))
                }
                // SQLite names the conversation's index first when both refuse: a run of that id
                // is what the caller needs to hear of.
                Err(Failed::Driver(e)) if unique_violation(&e) => {
                    let exists = query_optional(
                        conn,
                        &sql.run_exists,
                        &[Value::Text(new.id.to_string())],
                        |row| row.get::<_, i64>(0).map_err(classify),
                    )?
                    .is_some();
                    Err(match new.conversation_id {
                        _ if exists => StoreError::AlreadyExists(new.id),
                        Some(conversation_id) => StoreError::ConversationBusy {
                            agent: new.agent,
                            conversation_id,
                        },
                        None => classify(e),
                    })
                }
                Err(e) => Err(e.into()),
            }
        })
        .await
    }

    async fn load_run(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        self.blocking(move |conn, sql| {
            Ok(query_optional(
                conn,
                &sql.load_run,
                &[Value::Text(id.to_string())],
                run_from_row,
            )?)
        })
        .await
    }

    async fn load_head(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        self.load_run(id).await
    }

    async fn run_header(&self, id: RunId) -> StoreResult<Option<RunHeader>> {
        self.blocking(move |conn, sql| {
            Ok(query_optional(
                conn,
                &sql.run_header,
                &[Value::Text(id.to_string())],
                run_header_from_row,
            )?)
        })
        .await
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
        let wake_at = wake_at.map(truncate_ms);
        let state = json_text_owned(state)?;
        let write_key = write_key.map(|key| key.as_str().to_owned());
        let status = status.as_str().to_owned();
        let blobs = if blobs.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&blobs.iter().map(BlobId::as_str).collect::<Vec<_>>())
                    .map_err(StoreError::internal)?,
            )
        };
        let needs_transaction = body.is_some() || blobs.is_some();
        self.blocking(move |conn, sql| {
            // The commit's statements, on a connection or on a transaction over it.
            let run = move |conn: &Connection| -> StoreResult<RunRecord> {
                let mut head = head;
                if let Some(body) = body {
                    let context = query_optional(
                        conn,
                        &sql.commit_context,
                        &[Value::Text(id.to_string()), Value::Integer(expected_i64)],
                        |row| {
                            Ok((
                                row.get::<_, Option<String>>("head").map_err(classify)?,
                                row.get::<_, Option<i64>>("head_version")
                                    .map_err(classify)?,
                            ))
                        },
                    )?;
                    // No row at this version: the commit lost (or the run is gone, or this is a retry).
                    let Some((current_head, head_version)) = context else {
                        return commit_miss(conn, sql, id, expected, write_key.as_deref());
                    };
                    let current_head = current_head.as_deref().map(json_value).transpose()?;
                    let plan = plan_body(
                        &mut head,
                        current_head.as_ref(),
                        head_version,
                        expected_i64,
                        body,
                    )?;
                    let rows = plan.rows[plan.start..]
                        .iter()
                        .map(|row| json_text(&row.message))
                        .collect::<StoreResult<Vec<_>>>()?;
                    let start = i64::try_from(plan.start)
                        .map_err(|_| StoreError::InvalidInput("body start exceeds i64".into()))?;
                    let put = execute(
                        conn,
                        &sql.body_put,
                        &[
                            Value::Text(id.to_string()),
                            Value::Text(plan.generation.to_string()),
                            Value::Text(plan.writer.to_string()),
                            Value::Integer(to_ms(t)),
                            Value::Text(
                                serde_json::to_string(&rows).map_err(StoreError::internal)?,
                            ),
                            Value::Integer(start),
                        ],
                    );
                    match put {
                        Ok(_) => {}
                        // A live attempt wrote a different row of this slot.
                        Err(Failed::Driver(e)) if rule(&e) == Some("body_conflict") => {
                            return Err(StoreError::Conflict {
                                run: id,
                                expected,
                                actual: expected,
                            });
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                let head_text = head.as_ref().map(json_text).transpose()?;
                let updated = query_optional(
                    conn,
                    &sql.commit_run,
                    &[
                        Value::Text(status),
                        Value::Text(state),
                        opt_integer(wake_at.map(to_ms)),
                        Value::Integer(to_ms(t)),
                        opt_text(write_key.as_deref()),
                        opt_text(head_text.as_deref()),
                        Value::Text(id.to_string()),
                        Value::Integer(expected_i64),
                    ],
                    metadata_from_row,
                );
                let record = match updated {
                    Ok(Some(record)) => record,
                    Ok(None) => return commit_miss(conn, sql, id, expected, write_key.as_deref()),
                    // The run would be the second open one of its conversation.
                    Err(Failed::Driver(e)) if unique_violation(&e) => {
                        let owner = query_optional(
                            conn,
                            &sql.conversation_of,
                            &[Value::Text(id.to_string())],
                            |row| {
                                Ok((
                                    row.get::<_, String>("agent").map_err(classify)?,
                                    row.get::<_, Option<String>>("conversation_id")
                                        .map_err(classify)?,
                                ))
                            },
                        )?;
                        return Err(match owner {
                            Some((agent, Some(conversation_id))) => StoreError::ConversationBusy {
                                agent,
                                conversation_id,
                            },
                            _ => classify(e),
                        });
                    }
                    Err(e) => return Err(e.into()),
                };
                // After the compare-and-set: a refused commit (no run, stale version, a busy
                // conversation) answers its own error and writes nothing, and the reference needs
                // the run's row. A retry (the miss above) has its references from the first attempt.
                if let Some(blobs) = &blobs {
                    execute(
                        conn,
                        &sql.run_blob_put,
                        &[Value::Text(id.to_string()), Value::Text(blobs.clone())],
                    )?;
                }
                Ok(record)
            };
            // A commit with no rows and no blob references is one statement, atomic by itself; the
            // others are a transaction around two or three.
            if needs_transaction {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(classify)?;
                let record = run(&tx)?;
                tx.commit().map_err(classify)?;
                Ok(record)
            } else {
                run(conn)
            }
        })
        .await
    }

    async fn open_run_for_conversation(
        &self,
        agent: &str,
        conversation_id: &str,
    ) -> StoreResult<Option<RunRecord>> {
        let agent = agent.to_owned();
        let conversation_id = conversation_id.to_owned();
        self.blocking(move |conn, sql| {
            Ok(query_optional(
                conn,
                &sql.open_run,
                &[Value::Text(agent), Value::Text(conversation_id)],
                run_from_row,
            )?)
        })
        .await
    }

    async fn journal_get(&self, run: RunId, seq: u64) -> StoreResult<Option<JournalEntry>> {
        let Ok(seq) = i64::try_from(seq) else {
            return Ok(None);
        };
        self.blocking(move |conn, sql| {
            Ok(query_optional(
                conn,
                &sql.journal_get,
                &[Value::Text(run.to_string()), Value::Integer(seq)],
                entry_from_row,
            )?)
        })
        .await
    }

    async fn journal_put(&self, run: RunId, entry: JournalEntry) -> StoreResult<JournalEntry> {
        let seq = to_i64(entry.seq, "journal seq")?;
        let recorded_at = truncate_ms(entry.recorded_at);
        let payload = json_text_owned(entry.payload.clone())?;
        self.blocking(move |conn, sql| {
            let stored = query_optional(
                conn,
                &sql.journal_put,
                &[
                    Value::Text(run.to_string()),
                    Value::Integer(seq),
                    Value::Text(entry.name.clone()),
                    Value::Integer(i64::from(entry.ok)),
                    Value::Text(payload),
                    match &entry.signature {
                        Some(signature) => Value::Text(signature.clone()),
                        None => Value::Null,
                    },
                    Value::Integer(to_ms(recorded_at)),
                ],
                entry_from_row,
            );
            match stored {
                Ok(Some(stored)) => Ok(stored),
                Ok(None) => Err(StoreError::Corrupt(format!(
                    "journal entry {run}/{seq} was written and not returned"
                ))),
                // Another name at this position: the winner is read to say which.
                Err(Failed::Driver(e)) if rule(&e) == Some("nondeterminism") => {
                    let recorded = query_optional(
                        conn,
                        &sql.journal_get,
                        &[Value::Text(run.to_string()), Value::Integer(seq)],
                        entry_from_row,
                    )?
                    .ok_or_else(|| {
                        StoreError::Corrupt(format!("journal entry {run}/{seq} vanished"))
                    })?;
                    Err(StoreError::NonDeterminism {
                        run,
                        seq: entry.seq,
                        recorded: recorded.name,
                        requested: entry.name,
                    })
                }
                Err(Failed::Driver(e)) if foreign_key_violation(&e) => {
                    Err(StoreError::NotFound(run))
                }
                Err(e) => Err(e.into()),
            }
        })
        .await
    }

    async fn journal_list(&self, run: RunId) -> StoreResult<Vec<JournalEntry>> {
        self.blocking(move |conn, sql| {
            Ok(query_all(
                conn,
                &sql.journal_list,
                &[Value::Text(run.to_string())],
                entry_from_row,
            )?)
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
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
        let now = truncate_ms(now);
        let until = add_ttl(now, ttl);
        let (one, agents) = agent_match(agents)?;
        // The statements without the busy list leave `?6` out; it is bound to NULL.
        let (no_busy, busy) = if busy.is_empty() {
            (1, Value::Null)
        } else {
            let ids = busy.iter().map(RunId::to_string).collect::<Vec<_>>();
            (
                0,
                Value::Text(serde_json::to_string(&ids).map_err(StoreError::internal)?),
            )
        };
        let variant = one * 2 + no_busy;
        let worker = worker.to_owned();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        // Closed on purpose: a new scope must say here what it binds.
        let pinned = match scope {
            ClaimScope::Any => 0,
            ClaimScope::Pinned => 1,
        };
        self.blocking(move |conn, sql| {
            let mut leases = query_all(
                conn,
                &sql.claim_due[variant],
                &[
                    Value::Text(worker.clone()),
                    Value::Integer(to_ms(until)),
                    Value::Integer(pinned),
                    Value::Text(agents),
                    Value::Integer(to_ms(now)),
                    busy,
                    Value::Integer(limit),
                ],
                |row| {
                    Ok((
                        time_col(row, "sched_at")?,
                        Lease {
                            run: run_from_row(row)?,
                            worker: worker.clone(),
                            until,
                        },
                    ))
                },
            )?;
            // `RETURNING` has no order.
            leases.sort_by_key(|(sched, lease)| (*sched, lease.run.id));
            Ok(leases.into_iter().map(|(_, lease)| lease).collect())
        })
        .await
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
        let worker = worker.to_owned();
        self.blocking(move |conn, sql| {
            let changed = execute(
                conn,
                &sql.renew_lease,
                &[
                    Value::Integer(to_ms(until)),
                    Value::Text(id.to_string()),
                    Value::Text(worker),
                    Value::Integer(to_ms(now)),
                ],
            )?;
            Ok(changed == 1)
        })
        .await
    }

    async fn release_lease(&self, id: RunId, worker: &str) -> StoreResult<()> {
        let worker = worker.to_owned();
        self.blocking(move |conn, sql| {
            execute(
                conn,
                &sql.release_lease,
                &[Value::Text(id.to_string()), Value::Text(worker)],
            )?;
            Ok(())
        })
        .await
    }

    async fn release_worker_leases(&self, worker: &str) -> StoreResult<()> {
        let worker = worker.to_owned();
        self.blocking(move |conn, sql| {
            execute(conn, &sql.release_worker, &[Value::Text(worker)])?;
            Ok(())
        })
        .await
    }

    async fn lease_until(&self, id: RunId) -> StoreResult<Option<Timestamp>> {
        self.blocking(move |conn, sql| {
            query_optional(
                conn,
                &sql.lease_until,
                &[Value::Text(id.to_string())],
                |row| opt_time_col(row, "lease_until"),
            )
            .map(Option::flatten)
            .map_err(StoreError::from)
        })
        .await
    }

    async fn list_runs(&self, query: &RunQuery) -> StoreResult<Vec<RunRecord>> {
        let query = query.clone();
        self.blocking(move |conn, sql| {
            let (text, scope) = match &query.scope {
                ConversationScope::Exact(exact) => (&sql.list_exact, exact),
                ConversationScope::Prefix(prefix) => (&sql.list_prefix, prefix),
            };
            let mut params = run_filters(&query, scope)?;
            let limit = i64::try_from(query.limit).unwrap_or(i64::MAX);
            params.push(Value::Integer(limit));
            Ok(query_all(conn, text, &params, run_from_row)?)
        })
        .await
    }

    async fn activity(&self, agents: &[String], now: Timestamp) -> StoreResult<StoreActivity> {
        let at = to_ms(now);
        let (one, agents) = agent_match(agents)?;
        self.blocking(move |conn, sql| {
            let mut activity = query_optional(
                conn,
                &sql.activity[one],
                &[Value::Integer(at), Value::Text(agents.clone())],
                |row| {
                    let busy: i64 = row.get("busy").map_err(classify)?;
                    Ok(StoreActivity {
                        busy: u64::try_from(busy)
                            .map_err(|_| StoreError::Corrupt(format!("negative count {busy}")))?,
                        next_due_at: opt_time_col(row, "next_due_at")?,
                        open_runs: None,
                    })
                },
            )?
            .ok_or_else(|| StoreError::Corrupt("activity returned no row".into()))?;
            let by_epoch = query_all(
                conn,
                &sql.activity_epochs[one],
                &[Value::Text(agents)],
                |row| {
                    let epoch: i64 = row.get("epoch").map_err(classify)?;
                    let runs: i64 = row.get("runs").map_err(classify)?;
                    Ok((
                        u32::try_from(epoch)
                            .map_err(|_| StoreError::Corrupt(format!("epoch {epoch}")))?,
                        u64::try_from(runs)
                            .map_err(|_| StoreError::Corrupt(format!("negative count {runs}")))?,
                    ))
                },
            )?;
            activity.open_runs = Some(by_epoch.into_iter().collect());
            Ok(activity)
        })
        .await
    }

    async fn count_runs(&self, query: &RunQuery) -> StoreResult<u64> {
        let query = query.clone();
        self.blocking(move |conn, sql| {
            let (text, scope) = match &query.scope {
                ConversationScope::Exact(exact) => (&sql.count_exact, exact),
                ConversationScope::Prefix(prefix) => (&sql.count_prefix, prefix),
            };
            let params = run_filters(&query, scope)?;
            let count: i64 =
                query_optional(conn, text, &params[..4], |row| row.get(0).map_err(classify))?
                    .ok_or_else(|| StoreError::Corrupt("count returned no row".into()))?;
            u64::try_from(count).map_err(|_| StoreError::Corrupt(format!("negative count {count}")))
        })
        .await
    }

    async fn push_put(&self, new: NewPushConfig) -> StoreResult<PushRecord> {
        let t = now();
        let config = json_text_owned(new.config)?;
        let cursor = json_text_owned(new.cursor)?;
        let run = new.run;
        self.blocking(move |conn, sql| {
            let stored = query_optional(
                conn,
                &sql.push_put,
                &[
                    Value::Text(run.to_string()),
                    Value::Text(new.id),
                    Value::Text(new.agent),
                    Value::Text(new.owner),
                    Value::Text(config),
                    Value::Text(cursor),
                    Value::Integer(to_ms(t)),
                ],
                push_from_row,
            );
            match stored {
                Ok(Some(record)) => Ok(record),
                Ok(None) => Err(StoreError::Corrupt(format!(
                    "push config of run {run} was written and not returned"
                ))),
                Err(Failed::Driver(e)) if foreign_key_violation(&e) => {
                    Err(StoreError::NotFound(run))
                }
                Err(e) => Err(e.into()),
            }
        })
        .await
    }

    async fn push_list(&self, run: RunId) -> StoreResult<Vec<PushRecord>> {
        self.blocking(move |conn, sql| {
            Ok(query_all(
                conn,
                &sql.push_list,
                &[Value::Text(run.to_string())],
                push_from_row,
            )?)
        })
        .await
    }

    async fn push_delete(&self, run: RunId, id: &str) -> StoreResult<bool> {
        let id = id.to_owned();
        self.blocking(move |conn, sql| {
            let changed = execute(
                conn,
                &sql.push_delete,
                &[Value::Text(run.to_string()), Value::Text(id)],
            )?;
            Ok(changed == 1)
        })
        .await
    }

    async fn push_claim_due(
        &self,
        agents: &[String],
        worker: &str,
        now: Timestamp,
        ttl: Duration,
        limit: usize,
    ) -> StoreResult<Vec<PushRecord>> {
        let now = truncate_ms(now);
        let until = add_ttl(now, ttl);
        let (one, agents) = agent_match(agents)?;
        let worker = worker.to_owned();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.blocking(move |conn, sql| {
            let mut records = query_all(
                conn,
                &sql.push_claim[one],
                &[
                    Value::Text(worker),
                    Value::Integer(to_ms(until)),
                    Value::Text(agents),
                    Value::Integer(to_ms(now)),
                    Value::Integer(limit),
                ],
                push_from_row,
            )?;
            // `RETURNING` has no order.
            records.sort_by(|a, b| {
                (a.next_attempt_at, a.run, &a.id).cmp(&(b.next_attempt_at, b.run, &b.id))
            });
            Ok(records)
        })
        .await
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
        let cursor = json_text_owned(progress.cursor)?;
        let expected_i64 = to_i64(expected, "version")?;
        let state = progress.state.as_str().to_owned();
        let next_attempt_at = truncate_ms(progress.next_attempt_at);
        let updated = now();
        let id = id.to_owned();
        self.blocking(move |conn, sql| {
            let record = query_optional(
                conn,
                &sql.push_commit,
                &[
                    Value::Text(state),
                    Value::Text(cursor),
                    Value::Integer(i64::from(attempts)),
                    opt_text(progress.last_error.as_deref()),
                    Value::Integer(to_ms(next_attempt_at)),
                    Value::Integer(to_ms(updated)),
                    Value::Text(run.to_string()),
                    Value::Text(id.clone()),
                    Value::Integer(expected_i64),
                ],
                push_from_row,
            )?;
            if let Some(record) = record {
                return Ok(record);
            }
            let actual: Option<i64> = query_optional(
                conn,
                &sql.push_version,
                &[Value::Text(run.to_string()), Value::Text(id)],
                |row| row.get(0).map_err(classify),
            )?;
            match actual {
                None => Err(StoreError::NotFound(run)),
                Some(actual) => Err(StoreError::Conflict {
                    run,
                    expected,
                    actual: u64::try_from(actual).unwrap_or(0),
                }),
            }
        })
        .await
    }

    async fn purge_finished(&self, agent: &str, before: Timestamp) -> StoreResult<u64> {
        let agent = agent.to_owned();
        let before = to_ms(before);
        self.blocking(move |conn, sql| {
            // The runs (their journal, push configurations, body rows and blob references go with
            // them by foreign key), then the blobs nothing references any more.
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(classify)?;
            let purged = execute(
                &tx,
                &sql.purge_runs,
                &[Value::Text(agent), Value::Integer(before)],
            )?;
            execute(&tx, &sql.sweep_blobs, &[Value::Integer(before)])?;
            tx.commit().map_err(classify)?;
            Ok(purged as u64)
        })
        .await
    }

    fn keeps_bodies(&self) -> bool {
        true
    }

    async fn body_list(&self, run: RunId, generation: Uuid) -> StoreResult<Vec<BodyRow>> {
        self.blocking(move |conn, sql| {
            Ok(query_all(
                conn,
                &sql.body_list,
                &[
                    Value::Text(run.to_string()),
                    Value::Text(generation.to_string()),
                ],
                |row| {
                    let idx: i64 = row.get("idx").map_err(classify)?;
                    let idx = u32::try_from(idx)
                        .map_err(|_| StoreError::Corrupt(format!("negative body index {idx}")))?;
                    Ok(BodyRow {
                        idx,
                        message: json_value(&row.get::<_, String>("message").map_err(classify)?)?,
                    })
                },
            )?)
        })
        .await
    }

    async fn gc_body(
        &self,
        run: RunId,
        keep_generation: Uuid,
        before: Timestamp,
    ) -> StoreResult<u64> {
        let before = to_ms(before);
        self.blocking(move |conn, sql| {
            let changed = execute(
                conn,
                &sql.gc_body,
                &[
                    Value::Text(run.to_string()),
                    Value::Text(keep_generation.to_string()),
                    Value::Integer(before),
                ],
            )?;
            Ok(changed as u64)
        })
        .await
    }

    fn keeps_blobs(&self) -> bool {
        true
    }

    async fn put_blob(&self, id: &BlobId, bytes: &[u8]) -> StoreResult<()> {
        let digest = id.as_str().to_owned();
        let bytes = bytes.to_vec();
        let created = now();
        self.blocking(move |conn, sql| {
            execute(
                conn,
                &sql.put_blob,
                &[
                    Value::Text(digest),
                    Value::Blob(bytes),
                    Value::Integer(to_ms(created)),
                ],
            )?;
            Ok(())
        })
        .await
    }

    async fn blob_stored(&self, id: &BlobId) -> StoreResult<bool> {
        let digest = id.as_str().to_owned();
        self.blocking(move |conn, sql| {
            Ok(
                query_optional(conn, &sql.blob_stored, &[Value::Text(digest)], |row| {
                    row.get::<_, i64>(0).map_err(classify)
                })?
                .is_some(),
            )
        })
        .await
    }

    async fn get_blob(&self, id: &BlobId) -> StoreResult<Option<Vec<u8>>> {
        let digest = id.as_str().to_owned();
        self.blocking(move |conn, sql| {
            Ok(query_optional(
                conn,
                &sql.get_blob,
                &[Value::Text(digest)],
                |row| row.get::<_, Vec<u8>>(0).map_err(classify),
            )?)
        })
        .await
    }

    async fn purge_blobs(&self, before: Timestamp) -> StoreResult<u64> {
        let before = to_ms(before);
        self.blocking(move |conn, sql| {
            let changed = execute(conn, &sql.sweep_blobs, &[Value::Integer(before)])?;
            Ok(changed as u64)
        })
        .await
    }
}

// ---------------------------------------------------------------------------------------------
// Rows, JSON, time and errors
// ---------------------------------------------------------------------------------------------

/// The parameters a listing and a count share (`?1` the agent, `?2` the scope's text, `?3` the
/// status list as JSON, `?4` the lower bound on the update time; a listing adds `?5` and `?6`, the
/// keyset position, and `?7`, the limit). NULL filters nothing.
fn run_filters(query: &RunQuery, scope: &str) -> StoreResult<Vec<Value>> {
    let statuses = match &query.statuses {
        Some(statuses) => Value::Text(
            serde_json::to_string(&statuses.iter().map(|s| s.as_str()).collect::<Vec<_>>())
                .map_err(StoreError::internal)?,
        ),
        None => Value::Null,
    };
    let (after_at, after_id) = match query.after {
        Some((at, id)) => (Value::Integer(to_ms(at)), Value::Text(id.to_string())),
        None => (Value::Null, Value::Null),
    };
    Ok(vec![
        Value::Text(query.agent.clone()),
        Value::Text(scope.to_owned()),
        statuses,
        opt_integer(query.updated_since.map(to_ms)),
        after_at,
        after_id,
    ])
}

/// What a statement can fail with: the driver (a constraint a caller maps) or a row that could
/// not be read.
enum Failed {
    Driver(rusqlite::Error),
    Store(StoreError),
}

impl From<rusqlite::Error> for Failed {
    fn from(err: rusqlite::Error) -> Self {
        Self::Driver(err)
    }
}

impl From<StoreError> for Failed {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

impl From<Failed> for StoreError {
    fn from(failed: Failed) -> Self {
        match failed {
            Failed::Driver(err) => classify(err),
            Failed::Store(err) => err,
        }
    }
}

/// A commit that changed no row: the run is gone, the commit is the retry of one that landed
/// (the next version, under the same key: the recorded run), or another commit won.
fn commit_miss(
    conn: &Connection,
    sql: &Sql,
    id: RunId,
    expected: u64,
    write_key: Option<&str>,
) -> StoreResult<RunRecord> {
    let current = query_optional(
        conn,
        &sql.commit_state,
        &[Value::Text(id.to_string())],
        |row| {
            Ok((
                metadata_from_row(row)?,
                row.get::<_, Option<String>>("last_write_key")
                    .map_err(classify)?,
            ))
        },
    )?;
    match current {
        None => Err(StoreError::NotFound(id)),
        Some((record, last_key))
            if record.version == expected + 1
                && write_key.is_some()
                && write_key == last_key.as_deref() =>
        {
            Ok(record)
        }
        Some((record, _)) => Err(StoreError::Conflict {
            run: id,
            expected,
            actual: record.version,
        }),
    }
}

/// The code of a trigger's refusal (`RAISE(ABORT, 'adam:<code>')`).
fn rule(err: &rusqlite::Error) -> Option<&str> {
    match err {
        rusqlite::Error::SqliteFailure(e, Some(message))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER =>
        {
            message.strip_prefix("adam:")
        }
        _ => None,
    }
}

fn run_from_row(row: &Row) -> StoreResult<RunRecord> {
    let mut run = metadata_from_row(row)?;
    run.state = json_value(&row.get::<_, String>("state").map_err(classify)?)?;
    Ok(run)
}

fn metadata_from_row(row: &Row) -> StoreResult<RunRecord> {
    Ok(RunRecord {
        id: RunId(uuid_col(row, "id")?),
        agent: row.get("agent").map_err(classify)?,
        conversation_id: row.get("conversation_id").map_err(classify)?,
        parent_id: opt_uuid_col(row, "parent_id")?.map(RunId),
        status: run_status(row)?,
        state: Json::Null,
        wake_at: opt_time_col(row, "wake_at")?,
        version: version_col(row, "version")?,
        created_at: time_col(row, "created_at")?,
        updated_at: time_col(row, "updated_at")?,
    })
}

fn run_header_from_row(row: &Row) -> StoreResult<RunHeader> {
    Ok(RunHeader {
        id: RunId(uuid_col(row, "id")?),
        agent: row.get("agent").map_err(classify)?,
        conversation_id: row.get("conversation_id").map_err(classify)?,
        parent_id: opt_uuid_col(row, "parent_id")?.map(RunId),
        status: run_status(row)?,
        wake_at: opt_time_col(row, "wake_at")?,
        version: version_col(row, "version")?,
        created_at: time_col(row, "created_at")?,
        updated_at: time_col(row, "updated_at")?,
        lease_until: opt_time_col(row, "lease_until")?,
    })
}

fn push_from_row(row: &Row) -> StoreResult<PushRecord> {
    let state: String = row.get("state").map_err(classify)?;
    let attempts: i64 = row.get("attempts").map_err(classify)?;
    Ok(PushRecord {
        run: RunId(uuid_col(row, "run_id")?),
        id: row.get("id").map_err(classify)?,
        agent: row.get("agent").map_err(classify)?,
        owner: row.get("owner").map_err(classify)?,
        config: json_value(&row.get::<_, String>("config").map_err(classify)?)?,
        cursor: json_value(&row.get::<_, String>("cursor").map_err(classify)?)?,
        state: PushState::parse(&state)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown push state {state:?}")))?,
        attempts: u32::try_from(attempts)
            .map_err(|_| StoreError::Corrupt(format!("negative attempts {attempts}")))?,
        last_error: row.get("last_error").map_err(classify)?,
        next_attempt_at: time_col(row, "next_attempt_at")?,
        version: version_col(row, "version")?,
        created_at: time_col(row, "created_at")?,
        updated_at: time_col(row, "updated_at")?,
    })
}

fn entry_from_row(row: &Row) -> StoreResult<JournalEntry> {
    let seq: i64 = row.get("seq").map_err(classify)?;
    Ok(JournalEntry {
        seq: u64::try_from(seq).map_err(|_| StoreError::Corrupt(format!("negative seq {seq}")))?,
        name: row.get("name").map_err(classify)?,
        ok: row.get::<_, i64>("ok").map_err(classify)? != 0,
        payload: json_value(&row.get::<_, String>("payload").map_err(classify)?)?,
        recorded_at: time_col(row, "recorded_at")?,
        signature: row.get("signature").map_err(classify)?,
    })
}

fn run_status(row: &Row) -> StoreResult<RunStatus> {
    let status: String = row.get("status").map_err(classify)?;
    RunStatus::parse(&status)
        .ok_or_else(|| StoreError::Corrupt(format!("unknown run status {status:?}")))
}

fn version_col(row: &Row, column: &str) -> StoreResult<u64> {
    let value: i64 = row.get(column).map_err(classify)?;
    u64::try_from(value).map_err(|_| StoreError::Corrupt(format!("negative {column} {value}")))
}

fn time_col(row: &Row, column: &str) -> StoreResult<Timestamp> {
    let value: i64 = row.get(column).map_err(classify)?;
    from_ms(value)
}

/// Whether `table` has `column`, asked of SQLite's own catalogue: the one way to add a column to a
/// file of an earlier version without an `ADD COLUMN IF NOT EXISTS` it does not have.
fn has_column(conn: &Connection, table: &str, column: &str) -> StoreResult<bool> {
    let mut statement = conn
        .prepare(&format!("PRAGMA table_xinfo({table})"))
        .map_err(classify)?;
    let mut rows = statement.query([]).map_err(classify)?;
    while let Some(row) = rows.next().map_err(classify)? {
        let name: String = row.get("name").map_err(classify)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn opt_time_col(row: &Row, column: &str) -> StoreResult<Option<Timestamp>> {
    row.get::<_, Option<i64>>(column)
        .map_err(classify)?
        .map(from_ms)
        .transpose()
}

fn uuid_col(row: &Row, column: &str) -> StoreResult<Uuid> {
    let text: String = row.get(column).map_err(classify)?;
    Uuid::parse_str(&text)
        .map_err(|e| StoreError::Corrupt(format!("{column} {text:?} is not a UUID: {e}")))
}

fn opt_uuid_col(row: &Row, column: &str) -> StoreResult<Option<Uuid>> {
    row.get::<_, Option<String>>(column)
        .map_err(classify)?
        .map(|text| {
            Uuid::parse_str(&text)
                .map_err(|e| StoreError::Corrupt(format!("{column} {text:?} is not a UUID: {e}")))
        })
        .transpose()
}

/// A timestamp as the column holds it: whole milliseconds since the epoch, floored as
/// [`truncate_ms`] floors.
fn to_ms(t: Timestamp) -> i64 {
    truncate_ms(t).as_millisecond()
}

/// A millisecond count back to a [`Timestamp`], through seconds and nanoseconds: jiff's
/// `from_millisecond` refuses the last 999 ms of its own range, which [`to_ms`] may produce.
fn from_ms(ms: i64) -> StoreResult<Timestamp> {
    let second = ms.div_euclid(1_000);
    let nanosecond = i32::try_from(ms.rem_euclid(1_000) * 1_000_000)
        .map_err(|_| StoreError::Corrupt(format!("millisecond {ms} is out of range")))?;
    JiffTimestamp::new(second, nanosecond)
        .map(Timestamp)
        .map_err(|e| StoreError::Corrupt(format!("millisecond {ms} is out of range: {e}")))
}

fn json_text(value: &Json) -> StoreResult<String> {
    serde_json::to_string(storable(value).as_ref()).map_err(StoreError::internal)
}

fn json_text_owned(value: Json) -> StoreResult<String> {
    serde_json::to_string(&storable_owned(value)).map_err(StoreError::internal)
}

fn json_value(text: &str) -> StoreResult<Json> {
    serde_json::from_str(text).map_err(StoreError::corrupt_source)
}

fn opt_text(value: Option<&str>) -> Value {
    value.map_or(Value::Null, |value| Value::Text(value.to_owned()))
}

fn opt_integer(value: Option<i64>) -> Value {
    value.map_or(Value::Null, Value::Integer)
}

fn to_i64(n: u64, what: &str) -> StoreResult<i64> {
    i64::try_from(n).map_err(|_| StoreError::InvalidInput(format!("{what} {n} exceeds i64::MAX")))
}

/// The first row of a statement, prepared once per connection.
fn query_optional<T>(
    conn: &Connection,
    text: &str,
    params: &[Value],
    read: impl FnOnce(&Row<'_>) -> StoreResult<T>,
) -> Result<Option<T>, Failed> {
    let mut statement = conn.prepare_cached(text)?;
    let mut rows = statement.query(params_from_iter(params.iter()))?;
    match rows.next()? {
        Some(row) => Ok(Some(read(row)?)),
        None => Ok(None),
    }
}

/// Every row of a statement, prepared once per connection.
fn query_all<T>(
    conn: &Connection,
    text: &str,
    params: &[Value],
    mut read: impl FnMut(&Row<'_>) -> StoreResult<T>,
) -> Result<Vec<T>, Failed> {
    let mut statement = conn.prepare_cached(text)?;
    let mut rows = statement.query(params_from_iter(params.iter()))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(read(row)?);
    }
    Ok(out)
}

/// A statement that returns no row, prepared once per connection: the rows it changed.
fn execute(conn: &Connection, text: &str, params: &[Value]) -> Result<usize, Failed> {
    let mut statement = conn.prepare_cached(text)?;
    Ok(statement.execute(params_from_iter(params.iter()))?)
}

fn constraint(err: &rusqlite::Error, extended: i32) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if e.code == ErrorCode::ConstraintViolation && e.extended_code == extended
    )
}

fn primary_key_violation(err: &rusqlite::Error) -> bool {
    constraint(err, rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY)
}

fn unique_violation(err: &rusqlite::Error) -> bool {
    constraint(err, rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

fn foreign_key_violation(err: &rusqlite::Error) -> bool {
    constraint(err, rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY)
}

fn classify(err: rusqlite::Error) -> StoreError {
    // A trigger's refusal no caller mapped: a write the schema does not allow.
    if let Some(code) = rule(&err) {
        return StoreError::InvalidInput(format!("the database refused the write: {code}"));
    }
    let class = match &err {
        rusqlite::Error::SqliteFailure(e, _) => match e.code {
            ErrorCode::DatabaseBusy
            | ErrorCode::DatabaseLocked
            | ErrorCode::OperationInterrupted
            | ErrorCode::SystemIoFailure
            | ErrorCode::DiskFull
            | ErrorCode::SchemaChanged => ErrorClass::Transient,
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase | ErrorCode::TypeMismatch => {
                ErrorClass::Corrupt
            }
            ErrorCode::ReadOnly | ErrorCode::CannotOpen | ErrorCode::PermissionDenied => {
                ErrorClass::Invalid
            }
            _ => ErrorClass::Internal,
        },
        rusqlite::Error::FromSqlConversionFailure(..)
        | rusqlite::Error::InvalidColumnType(..)
        | rusqlite::Error::InvalidColumnName(..)
        | rusqlite::Error::InvalidColumnIndex(..)
        | rusqlite::Error::Utf8Error(..) => ErrorClass::Corrupt,
        _ => ErrorClass::Internal,
    };
    StoreError::Backend {
        class,
        source: Box::new(err),
    }
}

/// The rows one commit writes and where they go: the one piece of control flow the database
/// cannot hold, since SQLite has no procedures (ADR 0094 S10).
struct BodyPlan {
    generation: Uuid,
    start: usize,
    writer: Uuid,
    rows: Vec<BodyRow>,
}

/// Resolve the generation and the rows a commit writes, and patch the head it carries.
fn plan_body(
    head: &mut Option<Json>,
    current_head: Option<&Json>,
    head_version: Option<i64>,
    expected: i64,
    body: BodyWrite,
) -> StoreResult<BodyPlan> {
    let BodyWrite {
        generation,
        rows,
        writer,
    } = body;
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The column is whole milliseconds and floors, as [`truncate_ms`] floors: a value before 1970
    /// with a fractional millisecond becomes the millisecond below, never toward zero. (The
    /// conformance suite cannot see this through the public API: `NewRun::wake_at`,
    /// `RunUpdate::wake_at` and `JournalEntry::ok` already truncate before the store is called.)
    #[test]
    fn a_pre_1970_sub_millisecond_is_floored() {
        let before: Timestamp = "1969-12-31T23:59:59.999500Z".parse().expect("a timestamp");
        let floored: Timestamp = "1969-12-31T23:59:59.999Z".parse().expect("a timestamp");
        assert_eq!(to_ms(before), -1, "floored, never toward zero");
        assert_eq!(from_ms(-1).expect("a millisecond"), floored);
    }
}
