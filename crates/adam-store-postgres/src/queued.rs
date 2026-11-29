//! The pgmq write path (feature `pgmq`, [ADR 0094](../../docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
//! decision 3, slice Q1).
//!
//! In `queue` mode the writes of a run that this slice carries, **the commit and the journal
//! append**, are messages on one of N pgmq queues (chosen by a hash of the run id). Every store
//! process runs one consumer task per queue. A consumer, in **one transaction**, reads a message
//! (`pgmq.read`), takes an advisory lock on the message's key, calls **the same function the direct
//! path calls** (`commit_run`, `journal_put`) with the message's arguments, writes the outcome into
//! the results table and archives the message. The caller waits by polling its result row; an
//! in-process wake only makes the poll answer sooner (a notification is never the truth).
//!
//! What keeps the order and the single application is not the queue but the function: it takes the
//! run's row lock, compares the version and honours the write key, so a second consumer, a
//! duplicate message, a redelivery or a writer that bypasses the queue cannot apply twice or out of
//! order. The queue adds a serialization point and a durable hand-off; the rules stay in the
//! database.
//!
//! The results table, `<prefix>write_result`, is created by [`Queued::prepare`] (called by
//! `migrate` in queue mode), **not** by the schema migration: a deployment on the direct path has
//! the same schema it always had.

use adam_cell::Cell;
use std::fmt;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use adam_core::{RunId, StoreError, StoreResult};
use adam_error::ErrorClass;
use adam_postgres::{AdamSqlState, classify, classify_pool};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, OnceCell};
use tokio::task::JoinHandle;
use tokio_postgres::Row;
use tokio_postgres::types::ToSql;
use uuid::Uuid;

/// Reads of one message after which a consumer that keeps failing (a failure that is not a refusal)
/// records the failure as the message's answer instead of leaving it to come back for ever. A
/// failed attempt commits its read, so the count survives and the message waits out its visibility
/// timeout before the next try.
const MAX_READS: i32 = 5;

/// How long an idle consumer sleeps when nothing wakes it: the poll that backs the in-process wake
/// (a notification is a latency optimisation, never the truth).
const IDLE_POLL: Duration = Duration::from_millis(250);

/// How long a result row is kept for a caller that retries.
const RESULT_KEEP: &str = "1 hour";

/// How often the first consumer deletes the result rows past [`RESULT_KEEP`].
const SWEEP_EVERY: Duration = Duration::from_secs(300);

/// The settings of the queue path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WriteQueueSettings {
    /// How many queues, 1 to 16. A run's writes are all on the one its id hashes to.
    pub queues: u32,
    /// The visibility timeout pgmq gives a message that is read: a message that was read and never
    /// archived (by a consumer that is not this crate's, or whose connection stalled after its
    /// read committed) is delivered again after it. Whole seconds, 1 to 86400.
    pub visibility_timeout: Duration,
    /// How long a caller waits for its result before it reports an ambiguous outcome.
    pub wait_timeout: Duration,
}

impl Default for WriteQueueSettings {
    fn default() -> Self {
        Self {
            queues: 4,
            visibility_timeout: Duration::from_secs(30),
            wait_timeout: Duration::from_secs(30),
        }
    }
}

impl WriteQueueSettings {
    /// Refuse a setting outside its range.
    pub(crate) fn validate(&self) -> StoreResult<()> {
        if !(1..=16).contains(&self.queues) {
            return Err(StoreError::InvalidInput(
                "write queues must be 1 to 16".into(),
            ));
        }
        let vt = self.visibility_timeout;
        if vt < Duration::from_secs(1) || vt > Duration::from_secs(86_400) {
            return Err(StoreError::InvalidInput(
                "the write queue's visibility timeout must be 1 second to 24 hours".into(),
            ));
        }
        if self.wait_timeout < Duration::from_millis(1) {
            return Err(StoreError::InvalidInput(
                "the write queue's wait timeout must be at least 1 millisecond".into(),
            ));
        }
        Ok(())
    }
}

/// The operation a message carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Commit,
    Journal,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Journal => "journal",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "commit" => Some(Self::Commit),
            "journal" => Some(Self::Journal),
            _ => None,
        }
    }
}

/// The arguments of one `commit_run` call, as a message carries them. A head that is absent (SQL
/// `NULL`) differs from a head that is the JSON `null`, so the first is `head_set: false`.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct CommitArgs {
    pub id: Uuid,
    pub expected: i64,
    pub status: String,
    pub state: Value,
    pub wake_at: Option<jiff::Timestamp>,
    pub now: jiff::Timestamp,
    pub write_key: Option<String>,
    pub head_set: bool,
    pub head: Value,
    pub has_body: bool,
    pub generation: Option<Uuid>,
    pub writer: Option<Uuid>,
    pub from: i32,
    pub idx: Vec<i32>,
    pub messages: Vec<Value>,
    pub blobs: Vec<String>,
}

/// The arguments of one `journal_put` call.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct JournalArgs {
    pub run: Uuid,
    pub seq: i64,
    pub name: String,
    pub ok: bool,
    pub payload: Value,
    pub signature: Option<String>,
    pub recorded_at: jiff::Timestamp,
}

/// A refusal the function raised, recorded as the message's answer: the same SQLSTATE, message and
/// detail the direct path would have received from the driver.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct RecordedError {
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
    pub constraint: Option<String>,
}

/// The code a consumer records when a message has failed [`MAX_READS`] times for a reason that is
/// not a refusal.
pub(crate) const ABANDONED: &str = "ADQ00";

impl RecordedError {
    /// The refusals that are the function's answer and never change on a second try: adam's own
    /// SQLSTATEs and the constraint violations the store maps (a unique violation of the
    /// open-conversation index, a missing parent, a character PostgreSQL cannot store).
    fn of(err: &tokio_postgres::Error) -> Option<Self> {
        let db = err.as_db_error()?;
        let code = db.code().code();
        let deterministic = AdamSqlState::from_code(code).is_some()
            || matches!(code, "23505" | "23503" | "22P05" | "22021");
        deterministic.then(|| Self {
            code: code.to_owned(),
            message: db.message().to_owned(),
            detail: db.detail().map(str::to_owned),
            constraint: db.constraint().map(str::to_owned),
        })
    }
}

/// What a call returns: the function's row, or the refusal it raised.
pub(crate) type Answer = Result<Row, RecordedError>;

/// The statements of the queue path, built once per store.
struct QueueSql {
    results: String,
    ddl: Vec<String>,
    installed: &'static str,
    send: &'static str,
    read: &'static str,
    archive: &'static str,
    lock: &'static str,
    exists: String,
    insert_ok: String,
    insert_error: String,
    sweep: String,
    apply_commit: String,
    apply_journal: String,
    poll_commit: String,
    poll_journal: String,
}

impl QueueSql {
    fn new(p: &str, commit_run: &str, journal_put: &str) -> Self {
        let t = format!("{p}write_result");
        let poll = |columns: &str| {
            format!(
                "SELECT w.error, r.* FROM {t} w \
                   LEFT JOIN LATERAL jsonb_to_record(w.result) AS r({columns}) ON true \
                  WHERE w.key = $1"
            )
        };
        Self {
            ddl: vec![
                format!(
                    "CREATE TABLE IF NOT EXISTS {t} (
                        key        uuid        PRIMARY KEY,
                        op         text        NOT NULL,
                        run_id     uuid        NOT NULL,
                        result     jsonb,
                        error      jsonb,
                        created_at timestamptz NOT NULL DEFAULT now(),
                        CONSTRAINT {p}write_result_one_answer CHECK ((result IS NULL) <> (error IS NULL))
                    )"
                ),
                format!(
                    "CREATE INDEX IF NOT EXISTS {p}write_result_created ON {t} (created_at)"
                ),
            ],
            installed: "SELECT to_regprocedure('pgmq.send(text,jsonb)') IS NOT NULL \
                           AND to_regprocedure('pgmq.read(text,integer,integer,jsonb)') IS NOT NULL \
                           AND to_regprocedure('pgmq.archive(text,bigint)') IS NOT NULL \
                           AND to_regprocedure('pgmq.create(text)') IS NOT NULL",
            send: "SELECT pgmq.send($1::text, $2::jsonb)",
            read: "SELECT msg_id, read_ct, message FROM pgmq.read($1::text, $2::int, 1)",
            archive: "SELECT pgmq.archive($1::text, $2::bigint)",
            lock: "SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))",
            exists: format!("SELECT 1 FROM {t} WHERE key = $1"),
            insert_ok: format!(
                "INSERT INTO {t} (key, op, run_id, result) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (key) DO NOTHING"
            ),
            insert_error: format!(
                "INSERT INTO {t} (key, op, run_id, error) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (key) DO NOTHING"
            ),
            sweep: format!("DELETE FROM {t} WHERE created_at < now() - interval '{RESULT_KEEP}'"),
            apply_commit: format!("SELECT to_jsonb(r) FROM ({commit_run}) r"),
            apply_journal: format!("SELECT to_jsonb(r) FROM ({journal_put}) r"),
            poll_commit: poll(
                "outcome text, actual bigint, id uuid, agent text, conversation_id text, \
                 parent_id uuid, status text, wake_at timestamptz, version bigint, \
                 created_at timestamptz, updated_at timestamptz",
            ),
            poll_journal: poll(
                "seq bigint, name text, ok boolean, payload jsonb, signature text, \
                 recorded_at timestamptz",
            ),
            results: t,
        }
    }

    fn poll(&self, op: Op) -> &str {
        match op {
            Op::Commit => &self.poll_commit,
            Op::Journal => &self.poll_journal,
        }
    }
}

struct Inner {
    pool: Pool,
    names: Vec<String>,
    settings: WriteQueueSettings,
    timeout_ms: u64,
    sql: QueueSql,
    /// One per queue: a producer wakes the consumer of the queue it wrote to.
    consumers: Vec<Notify>,
    /// Woken by a consumer after it commits a result, so a waiter polls at once.
    results: Notify,
    prepared: OnceCell<()>,
    tasks: Cell<Vec<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let tasks = match self.tasks.get_mut() {
            Ok(tasks) => tasks,
            Err(poisoned) => poisoned.into_inner(),
        };
        for task in tasks.drain(..) {
            task.abort();
        }
    }
}

/// The queue path of one store: cheap to clone, shared by its clones.
#[derive(Clone)]
pub(crate) struct Queued {
    inner: Arc<Inner>,
}

impl fmt::Debug for Queued {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Queued")
            .field("queues", &self.inner.names)
            .finish_non_exhaustive()
    }
}

impl Queued {
    pub(crate) fn new(
        pool: Pool,
        prefix: &str,
        settings: WriteQueueSettings,
        timeout_ms: u64,
        commit_run: &str,
        journal_put: &str,
    ) -> StoreResult<Self> {
        settings.validate()?;
        let names: Vec<String> = (0..settings.queues)
            .map(|i| format!("{prefix}w{i}"))
            .collect();
        Ok(Self {
            inner: Arc::new(Inner {
                pool,
                names,
                settings,
                timeout_ms,
                sql: QueueSql::new(prefix, commit_run, journal_put),
                consumers: (0..settings.queues).map(|_| Notify::new()).collect(),
                results: Notify::new(),
                prepared: OnceCell::new(),
                tasks: Cell::new(Vec::new()),
            }),
        })
    }

    /// Check that pgmq is installed (fail closed), create the results table and the queues, and
    /// start the consumers. Once per store; called by `migrate`.
    pub(crate) async fn prepare(&self) -> StoreResult<()> {
        let inner = &self.inner;
        inner
            .prepared
            .get_or_try_init(|| async {
                let mut object = inner.pool.get().await.map_err(classify_pool)?;
                let installed: bool = object
                    .query_one(inner.sql.installed, &[])
                    .await
                    .map_err(classify)?
                    .get(0);
                if !installed {
                    return Err(StoreError::InvalidInput(
                        "ADAM_STORE_WRITE_PATH=queue needs pgmq in the database (its extension, or \
                         pgmq-extension/sql/pgmq.sql of the pgmq repository): pgmq.send, read, \
                         archive and create are not all there"
                            .into(),
                    ));
                }
                let tx = object.transaction().await.map_err(classify)?;
                tx.execute(
                    "SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))",
                    &[&format!("adam-rs:write-queue:{}", inner.sql.results)],
                )
                .await
                .map_err(classify)?;
                for statement in &inner.sql.ddl {
                    tx.batch_execute(statement).await.map_err(classify)?;
                }
                for name in &inner.names {
                    tx.execute("SELECT pgmq.create($1::text)", &[name])
                        .await
                        .map_err(classify)?;
                }
                tx.commit().await.map_err(classify)?;
                inner.tasks.with(|tasks| {
                    for index in 0..inner.names.len() {
                        tasks.push(tokio::spawn(consume(Arc::downgrade(inner), index)));
                    }
                    Ok(())
                })
            })
            .await?;
        Ok(())
    }

    /// The name of the queue a run's writes go to.
    pub(crate) fn name_of(&self, run: RunId) -> String {
        self.inner.names[self.queue_of(run)].clone()
    }

    /// The queue a run's writes go to: a hash of its id, the same in every process.
    fn queue_of(&self, run: RunId) -> usize {
        let bytes = run.0.as_u128();
        let folded = (bytes >> 64) as u64 ^ bytes as u64;
        let count = self.inner.names.len().max(1) as u64;
        usize::try_from(folded % count).unwrap_or(0)
    }

    /// Send one write and wait for its answer. An `Err` is the queue's own failure (not prepared,
    /// the database, or the **ambiguous** timeout: the write may yet be applied, and the caller
    /// retries with the same write key); an `Ok(Err(..))` is the function's refusal.
    pub(crate) async fn call(&self, op: Op, run: RunId, args: Value) -> StoreResult<Answer> {
        let inner = &self.inner;
        if inner.prepared.get().is_none() {
            return Err(StoreError::InvalidInput(
                "the write queue is not prepared: call migrate first".into(),
            ));
        }
        let key = Uuid::new_v4();
        let index = self.queue_of(run);
        let message = json!({ "op": op.name(), "key": key, "run": run.0, "args": args });
        {
            let conn = inner.pool.get().await.map_err(classify_pool)?;
            let params: &[&(dyn ToSql + Sync)] = &[&inner.names[index], &message];
            conn.query_one(inner.sql.send, params)
                .await
                .map_err(classify)?;
        }
        inner.consumers[index].notify_one();
        let started = Instant::now();
        let mut delay = Duration::from_millis(2);
        loop {
            let wake = inner.results.notified();
            tokio::pin!(wake);
            wake.as_mut().enable();
            let row = {
                let conn = inner.pool.get().await.map_err(classify_pool)?;
                conn.query_opt(inner.sql.poll(op), &[&key])
                    .await
                    .map_err(classify)?
            };
            if let Some(row) = row {
                let error: Option<Value> = row.try_get("error").map_err(|e| {
                    StoreError::Corrupt(format!("a write result has no error column: {e}"))
                })?;
                return match error {
                    None => Ok(Ok(row)),
                    Some(error) => serde_json::from_value(error).map(Err).map_err(|e| {
                        StoreError::Corrupt(format!("an unreadable write error: {e}"))
                    }),
                };
            }
            let waited = started.elapsed();
            if waited >= inner.settings.wait_timeout {
                return Err(StoreError::Backend {
                    class: ErrorClass::Transient,
                    source: format!(
                        "the write queue did not answer within {:?}: the write may still be \
                         applied; retry with the same write key",
                        inner.settings.wait_timeout
                    )
                    .into(),
                });
            }
            let remaining = inner.settings.wait_timeout - waited;
            tokio::select! {
                () = &mut wake => {}
                () = tokio::time::sleep(delay.min(remaining)) => {}
            }
            delay = (delay * 2).min(Duration::from_millis(50));
        }
    }
}

/// One consumer: apply messages of one queue until the store is gone.
async fn consume(inner: Weak<Inner>, index: usize) {
    let mut last_sweep = Instant::now();
    let mut failures = 0u32;
    loop {
        let Some(inner) = inner.upgrade() else { return };
        match apply_one(&inner, index).await {
            Ok(true) => {
                failures = 0;
                continue;
            }
            Ok(false) => failures = 0,
            Err(error) => {
                failures = failures.saturating_add(1);
                tracing::warn!(queue = %inner.names[index], %error, "a write-queue consumer failed");
            }
        }
        if index == 0 && last_sweep.elapsed() >= SWEEP_EVERY {
            last_sweep = Instant::now();
            if let Ok(conn) = inner.pool.get().await {
                let _ = conn.execute(&inner.sql.sweep, &[]).await;
            }
        }
        let pause = if failures == 0 {
            IDLE_POLL
        } else {
            Duration::from_millis(250 * u64::from(failures.min(8)))
        };
        tokio::select! {
            () = inner.consumers[index].notified() => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}

/// The envelope of a message.
#[derive(Deserialize)]
struct Envelope {
    op: String,
    key: Uuid,
    run: Uuid,
    args: Value,
}

/// Read one message and apply it in one transaction; `false` when the queue is empty.
async fn apply_one(inner: &Inner, index: usize) -> StoreResult<bool> {
    let queue = &inner.names[index];
    let mut object = inner.pool.get().await.map_err(classify_pool)?;
    let mut tx = object.transaction().await.map_err(classify)?;
    if inner.timeout_ms > 0 {
        tx.batch_execute(&format!(
            "SET LOCAL statement_timeout = {}",
            inner.timeout_ms
        ))
        .await
        .map_err(classify)?;
    }
    let vt = i32::try_from(inner.settings.visibility_timeout.as_secs()).unwrap_or(i32::MAX);
    let read: &[&(dyn ToSql + Sync)] = &[queue, &vt];
    let Some(message) = tx.query_opt(inner.sql.read, read).await.map_err(classify)? else {
        return Ok(false);
    };
    let msg_id: i64 = message.get("msg_id");
    let read_ct: i32 = message.get("read_ct");
    let body: Value = message.get("message");
    let envelope: Envelope = match serde_json::from_value(body) {
        Ok(envelope) => envelope,
        Err(error) => {
            // Nobody can be waiting on a message with no key: set it aside.
            tracing::error!(queue = %queue, msg_id, %error, "an unreadable write-queue message");
            let archive: &[&(dyn ToSql + Sync)] = &[queue, &msg_id];
            tx.query_one(inner.sql.archive, archive)
                .await
                .map_err(classify)?;
            tx.commit().await.map_err(classify)?;
            return Ok(true);
        }
    };
    let Some(op) = Op::parse(&envelope.op) else {
        tracing::error!(queue = %queue, msg_id, op = %envelope.op, "an unknown write-queue operation");
        let archive: &[&(dyn ToSql + Sync)] = &[queue, &msg_id];
        tx.query_one(inner.sql.archive, archive)
            .await
            .map_err(classify)?;
        tx.commit().await.map_err(classify)?;
        return Ok(true);
    };
    let key = envelope.key;
    // Two deliveries of one key meet here: the second waits for the first's transaction, then
    // finds its answer and only archives.
    tx.query_one(inner.sql.lock, &[&key.to_string()])
        .await
        .map_err(classify)?;
    let answered = tx
        .query_opt(&inner.sql.exists, &[&key])
        .await
        .map_err(classify)?
        .is_some();
    if !answered {
        let savepoint = tx.transaction().await.map_err(classify)?;
        let applied = match op {
            Op::Commit => match serde_json::from_value::<CommitArgs>(envelope.args) {
                Ok(args) => Some(run_commit(&savepoint, &inner.sql.apply_commit, &args).await),
                Err(_) => None,
            },
            Op::Journal => match serde_json::from_value::<JournalArgs>(envelope.args) {
                Ok(args) => Some(run_journal(&savepoint, &inner.sql.apply_journal, &args).await),
                Err(_) => None,
            },
        };
        let (statement, outcome): (&str, Value) = match applied {
            Some(Ok(row)) => {
                savepoint.commit().await.map_err(classify)?;
                (inner.sql.insert_ok.as_str(), row.get::<_, Value>(0))
            }
            Some(Err(err)) => match RecordedError::of(&err) {
                Some(recorded) => {
                    savepoint.rollback().await.map_err(classify)?;
                    (inner.sql.insert_error.as_str(), to_value(&recorded))
                }
                None if read_ct >= MAX_READS => {
                    savepoint.rollback().await.map_err(classify)?;
                    let recorded = RecordedError {
                        code: ABANDONED.to_owned(),
                        message: format!("the write failed {read_ct} times: {err}"),
                        detail: None,
                        constraint: None,
                    };
                    (inner.sql.insert_error.as_str(), to_value(&recorded))
                }
                // Not a refusal: keep the read (its `read_ct` and its visibility timeout, so the
                // message is tried again later and a poison one is given up after `MAX_READS`),
                // answer nothing.
                None => {
                    savepoint.rollback().await.map_err(classify)?;
                    tx.commit().await.map_err(classify)?;
                    return Err(classify(err));
                }
            },
            None => {
                savepoint.rollback().await.map_err(classify)?;
                let recorded = RecordedError {
                    code: ABANDONED.to_owned(),
                    message: "the message's arguments are not readable".to_owned(),
                    detail: None,
                    constraint: None,
                };
                (inner.sql.insert_error.as_str(), to_value(&recorded))
            }
        };
        let insert: &[&(dyn ToSql + Sync)] = &[&key, &op.name(), &envelope.run, &outcome];
        tx.execute(statement, insert).await.map_err(classify)?;
    }
    let archive: &[&(dyn ToSql + Sync)] = &[queue, &msg_id];
    tx.query_one(inner.sql.archive, archive)
        .await
        .map_err(classify)?;
    tx.commit().await.map_err(classify)?;
    inner.results.notify_waiters();
    Ok(true)
}

fn to_value(error: &RecordedError) -> Value {
    serde_json::to_value(error).unwrap_or(Value::Null)
}

/// The function call of one commit message: the same statement the direct path runs.
async fn run_commit(
    tx: &deadpool_postgres::Transaction<'_>,
    statement: &str,
    args: &CommitArgs,
) -> Result<Row, tokio_postgres::Error> {
    let head: Option<&Value> = args.head_set.then_some(&args.head);
    let params: &[&(dyn ToSql + Sync)] = &[
        &args.id,
        &args.expected,
        &args.status,
        &args.state,
        &args.wake_at,
        &args.now,
        &args.write_key,
        &head,
        &args.has_body,
        &args.generation,
        &args.writer,
        &args.from,
        &args.idx,
        &args.messages,
        &args.blobs,
    ];
    tx.query_one(statement, params).await
}

/// The function call of one journal message.
async fn run_journal(
    tx: &deadpool_postgres::Transaction<'_>,
    statement: &str,
    args: &JournalArgs,
) -> Result<Row, tokio_postgres::Error> {
    let params: &[&(dyn ToSql + Sync)] = &[
        &args.run,
        &args.seq,
        &args.name,
        &args.ok,
        &args.payload,
        &args.signature,
        &args.recorded_at,
    ];
    tx.query_one(statement, params).await
}
