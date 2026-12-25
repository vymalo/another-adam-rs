//! [`PgMemory`]: the PostgreSQL adapter of adam-memory's L2 [`Memory`] port (ADR 0081's decisions
//! 2 and 4), behind the `memory` feature.
//!
//! One [`PgMemory`] is configured with one [`MemoryScope`] and stores its lessons in
//! `<prefix>memory_lesson` (schema version 10: [`PgStore::migrate`](crate::PgStore) creates the
//! table, and so does `PgMemory::migrate`). Two adapters over one database with two scopes never
//! read, overwrite or retire each other's lessons, because every key and every query carries the
//! configured scope. Its semantics are the in-process reference's
//! ([`InProcessMemory`](adam_memory::InProcessMemory)) exactly: a draft is prepared by the port's
//! own [`prepare`], then **one call** of the database function `memory_record` takes a
//! `pg_advisory_xact_lock` over the scope and the audience, refuses `AudienceFull` when a new or revived served
//! lesson would exceed the bound (the check is inside the function, so sixteen writers on one audience stay within
//! the limit), and upserts keeping the stored creation time; `recall` (`memory_recall`) serves only `active` lessons,
//! the freshest first; `retire` (`memory_retire`) keeps the lesson and stops serving it; `forget` is one `DELETE` of the
//! lesson's row, in any state (a single statement is atomic, so it needs no function of the schema).
//!
//! # No bridge
//!
//! [`Memory`] is an async port (ADR 0093 decision 1), so every call awaits the pool and the driver
//! directly: a [`PgMemory`] owns no runtime and blocks no thread, and runs on whatever runtime
//! awaits it. No transaction is held open while caller code runs.
//!
//! Timestamps are `TIMESTAMPTZ`, so they keep microseconds where the in-process reference keeps
//! nanoseconds: two writes less than a microsecond apart compare equal here and are ordered by
//! root cause, the port's stable tie-break, while the reference would order them by time. A recall
//! still serves the freshest first, and the port's five-millisecond case is unaffected.

use std::sync::Arc;

use adam_core::StoreResult;
use adam_core::time::Timestamp;
use adam_memory::{
    Audience, DynMemory, Lesson, LessonDraft, LessonSettings, LessonState, Memory, MemoryError,
    MemoryResult, MemoryScope, MemoryScopes, prepare,
};
use adam_postgres::{PgConfig, classify, classify_pool};
use async_trait::async_trait;
use deadpool_postgres::Pool;
use serde_json::Value;
use tokio_postgres::Row;
use tokio_postgres::types::{FromSql, ToSql};

use crate::{DEFAULT_POOL_SIZE, check_table_prefix, memory_lesson_ddl, migrate_lock_key};

/// What a decode failure and a stored value that breaks the port's rules are reported under: the
/// table's plain name, stable across prefixes.
const CORRUPT_PATH: &str = "memory_lesson";

/// The lesson columns a read returns: everything of a [`Lesson`] but its scope, which the adapter
/// was configured with and does not store in the record.
const LESSON_COLUMNS: &str = "audience, root_cause, remedy, rationale, anchors, sources, review, state, created, updated, \
     retired_at";

/// SQL text with table names baked in, built once per [`PgMemory`] (like [`Sql`](crate::Sql) for
/// the store). Every operation is one call of a database function (ADR 0094, M1): the audience
/// limit, the lock and the upsert are inside `record`.
#[derive(Clone, Debug)]
struct MemSql {
    /// The advisory-lock key every migrator of this prefix takes (`PgStore::migrate`'s too).
    migrate_lock: String,
    migrate: Vec<Arc<str>>,
    lock_migrate: Arc<str>,
    record: Arc<str>,
    recall: Arc<str>,
    retire: Arc<str>,
    forget: Arc<str>,
}

impl MemSql {
    fn new(p: &str) -> Self {
        Self {
            migrate: memory_lesson_ddl(p),
            migrate_lock: migrate_lock_key(p),
            // The migration's own lock: `adam-rs:migrate:{prefix}`, the key every migrator of this
            // prefix takes (`PgStore::migrate`'s transaction takes it too).
            lock_migrate: Arc::from("SELECT pg_advisory_xact_lock(hashtext($1))"),
            record: Arc::from(format!(
                "SELECT outcome, {LESSON_COLUMNS} FROM {p}memory_record($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)"
            )),
            recall: Arc::from(format!(
                "SELECT {LESSON_COLUMNS} FROM {p}memory_recall($1, $2)"
            )),
            retire: Arc::from(format!(
                "SELECT {LESSON_COLUMNS} FROM {p}memory_retire($1, $2, $3, $4)"
            )),
            // A plain delete: one statement is atomic, so it needs no function of the schema.
            forget: Arc::from(format!(
                "DELETE FROM {p}memory_lesson WHERE scope = $1 AND audience = $2 AND root_cause = $3"
            )),
        }
    }
}

/// A [`Memory`] on PostgreSQL: one configured [`MemoryScope`], one table.
///
/// Built with [`PgMemory::connect`] (like [`PgStore::connect`](crate::PgStore), a pool of
/// [`DEFAULT_POOL_SIZE`] connections and one opened at once) or [`PgMemory::from_pool`] (your own
/// `deadpool_postgres::Pool`). Call `migrate()` before first use unless the store schema is
/// migrated already: **[`PgStore::migrate`](crate::PgStore) creates `<prefix>memory_lesson` at
/// schema version 10**, whatever the `memory` feature says.
///
/// Every call of the async [`Memory`] port awaits the pool directly; the adapter owns no runtime.
#[derive(Debug)]
pub struct PgMemory {
    pool: Pool,
    sql: MemSql,
    settings: LessonSettings,
    scope: MemoryScope,
}

impl PgMemory {
    /// Connect with a pool of [`DEFAULT_POOL_SIZE`] connections and open a connection now, so a
    /// database that does not answer fails here and not at the first call. Call
    /// [`migrate`](Self::migrate) before first use (unless [`PgStore::migrate`](crate::PgStore)
    /// ran on this database).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`](adam_core::StoreError::InvalidInput) (class `Invalid`) on a URL or prefix the driver refuses, and
    /// [`StoreError`](adam_core::StoreError) with its own class on a pool that cannot be built or a database that does
    /// not answer — the same classes [`PgStore::connect`](crate::PgStore) gives them. A
    /// deployment validates its configuration at startup and exits 78 on the invalid ones (ADR
    /// 0081 decision 12); a retrying caller must not retry an `Invalid`.
    pub async fn connect(
        url: &str,
        settings: LessonSettings,
        scope: MemoryScope,
    ) -> StoreResult<Self> {
        let config = PgConfig::parse(url)?;
        let pool = config.pool(DEFAULT_POOL_SIZE as usize)?;
        let memory = Self::from_pool(pool, settings, scope);
        memory.ping().await?;
        Ok(memory)
    }

    /// Open one connection now, to learn whether the database answers.
    async fn ping(&self) -> StoreResult<()> {
        let client = self.pool.get().await.map_err(classify_pool)?;
        let stmt = client.prepare_cached("SELECT 1").await.map_err(classify)?;
        client.query_one(&stmt, &[]).await.map_err(classify)?;
        Ok(())
    }

    /// Use an existing pool (default table prefix `adam_`), e.g. the one the run store already
    /// uses with a table prefix of its own. Sizing is the caller's. Opens no connection.
    #[must_use]
    pub fn from_pool(pool: Pool, settings: LessonSettings, scope: MemoryScope) -> Self {
        Self {
            pool,
            sql: MemSql::new("adam_"),
            settings,
            scope,
        }
    }

    /// Use a different table-name prefix (default `adam_`), the same rule as
    /// [`PgStore::with_table_prefix`](crate::PgStore). Every key and query also carries the
    /// configured scope, so a prefix is isolation of the tables, not of an L2 scope.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`](adam_core::StoreError::InvalidInput) (class `Invalid`) on a prefix that is not `[a-z0-9_]`, at most
    /// 40 characters and starting with a letter or underscore.
    pub fn with_table_prefix(mut self, prefix: &str) -> StoreResult<Self> {
        check_table_prefix(prefix)?;
        self.sql = MemSql::new(prefix);
        Ok(self)
    }

    /// The pool this memory uses, e.g. to share it with the run store or a test's admin calls.
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    /// The scope it is configured with. Every key and every query carries it.
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }

    /// Create `<prefix>memory_lesson` and its recall index (schema version 10's DDL), idempotent,
    /// under the migrate advisory-lock key `adam-rs:migrate:{prefix}` (the one
    /// [`PgStore::migrate`](crate::PgStore) serialises on), without touching the `meta` version
    /// row. **[`PgStore::migrate`](crate::PgStore) also creates the table** at schema version 10:
    /// this is only for a deployment that built without its store migration or without the
    /// `memory` feature of its binary earlier.
    ///
    /// # Errors
    ///
    /// [`StoreError`](adam_core::StoreError) with the driver's class, as [`PgStore::migrate`](crate::PgStore): a
    /// connection loss is `Transient`, a rejected statement `Internal`.
    pub async fn migrate(&self) -> StoreResult<()> {
        let lock = self.sql.migrate_lock.clone();
        let mut client = self.pool.get().await.map_err(classify_pool)?;
        let tx = client.transaction().await.map_err(classify)?;
        let stmt = tx
            .prepare_cached(&self.sql.lock_migrate)
            .await
            .map_err(classify)?;
        tx.execute(&stmt, &[&lock]).await.map_err(classify)?;
        for stmt in &self.sql.migrate {
            tx.batch_execute(stmt).await.map_err(classify)?;
        }
        tx.commit().await.map_err(classify)
    }

    /// `record`: one call of `memory_record`, which takes the audience's lock, checks the limit
    /// and upserts.
    async fn record_stored(&self, prepared: &Lesson) -> MemoryResult<Lesson> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let scope = self.scope.as_str().to_owned();
        let audience = prepared.audience.as_str().to_owned();
        let limit = self.settings.limits.lessons_per_audience;
        let limit_sql = i64::try_from(limit).unwrap_or(i64::MAX);
        let anchors = Value::Array(
            prepared
                .anchors
                .iter()
                .map(|anchor| Value::String(anchor.clone()))
                .collect(),
        );
        let sources = Value::Array(
            prepared
                .provenance
                .sources
                .iter()
                .map(|source| Value::String(source.clone()))
                .collect(),
        );
        let state = state_text(prepared.state).to_owned();
        let (created, updated) = (prepared.created.0, prepared.updated.0);
        let params: &[&(dyn ToSql + Sync)] = &[
            &scope,
            &audience,
            &prepared.root_cause,
            &prepared.remedy,
            &prepared.rationale,
            &anchors,
            &sources,
            &prepared.provenance.review,
            &state,
            &created,
            &updated,
            &limit_sql,
        ];
        let stmt = client
            .prepare_cached(&self.sql.record)
            .await
            .map_err(MemoryError::backend)?;
        let row = client
            .query_one(&stmt, params)
            .await
            .map_err(MemoryError::backend)?;
        let outcome: String = decode(&row, "outcome")?;
        match outcome.as_str() {
            "ok" => lesson_from_row(&row),
            // A refusal stores nothing.
            "full" => Err(MemoryError::AudienceFull { limit }),
            other => Err(corrupt(format!(
                "memory_record answered the unknown outcome {other:?}"
            ))),
        }
    }

    async fn recall_stored(&self, audience: &str) -> MemoryResult<Vec<Lesson>> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let scope = self.scope.as_str().to_owned();
        let audience = audience.to_owned();
        let stmt = client
            .prepare_cached(&self.sql.recall)
            .await
            .map_err(MemoryError::backend)?;
        let rows = client
            .query(&stmt, &[&scope, &audience])
            .await
            .map_err(MemoryError::backend)?;
        rows.iter().map(lesson_from_row).collect()
    }

    async fn retire_stored(&self, audience: &str, root_cause: &str) -> MemoryResult<Lesson> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let scope = self.scope.as_str().to_owned();
        let audience = audience.to_owned();
        let root_cause = root_cause.to_owned();
        let at = Timestamp::now().0;
        let stmt = client
            .prepare_cached(&self.sql.retire)
            .await
            .map_err(MemoryError::backend)?;
        let row = client
            .query_opt(&stmt, &[&scope, &audience, &root_cause, &at])
            .await
            .map_err(MemoryError::backend)?;
        row.map_or_else(
            || Err(MemoryError::LessonNotFound(root_cause.clone())),
            |row| lesson_from_row(&row),
        )
    }
}

impl PgMemory {
    async fn forget_stored(&self, audience: &str, root_cause: &str) -> MemoryResult<bool> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let scope = self.scope.as_str().to_owned();
        let audience = audience.to_owned();
        let root_cause = root_cause.to_owned();
        let stmt = client
            .prepare_cached(&self.sql.forget)
            .await
            .map_err(MemoryError::backend)?;
        let deleted = client
            .execute(&stmt, &[&scope, &audience, &root_cause])
            .await
            .map_err(MemoryError::backend)?;
        Ok(deleted > 0)
    }
}

#[async_trait]
impl Memory for PgMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        self.scope.validate()?;
        let prepared = prepare(&self.scope, draft, &self.settings, Timestamp::now())?;
        self.record_stored(&prepared).await
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.scope.validate()?;
        audience.validate()?;
        self.recall_stored(audience.as_str()).await
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.scope.validate()?;
        audience.validate()?;
        self.retire_stored(audience.as_str(), root_cause).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        audience.validate()?;
        self.forget_stored(audience.as_str(), root_cause).await
    }
}

impl MemoryScopes for PgMemory {
    /// The same store, connection and settings, for `scope`.
    fn open(&self, scope: &MemoryScope) -> DynMemory {
        Arc::new(Self {
            scope: scope.clone(),
            pool: self.pool.clone(),
            sql: self.sql.clone(),
            settings: self.settings.clone(),
        })
    }
}

/// The state as the `state` column holds it. A closed set: a new state must fail to compile here.
fn state_text(state: LessonState) -> &'static str {
    match state {
        LessonState::Proposed => "proposed",
        LessonState::Active => "active",
        LessonState::Retired => "retired",
    }
}

/// One column of a row, by name. A failure here is stored data that breaks the port's rules or a
/// schema the adapter does not expect: [`MemoryError::Corrupt`], never retried for ever.
fn decode<'a, T: FromSql<'a>>(row: &'a Row, column: &str) -> MemoryResult<T> {
    row.try_get(column).map_err(|err| corrupt(err.to_string()))
}

fn corrupt(reason: String) -> MemoryError {
    MemoryError::Corrupt {
        path: CORRUPT_PATH.to_owned(),
        reason,
    }
}

/// A row of [`LESSON_COLUMNS`] as the [`Lesson`] it is. The port's own serde is the decoder (the
/// type is non-exhaustive: another crate cannot build one), so a stored row that cannot become a
/// `Lesson` is [`MemoryError::Corrupt`].
fn lesson_from_row(row: &Row) -> MemoryResult<Lesson> {
    let audience: String = decode(row, "audience")?;
    let root_cause: String = decode(row, "root_cause")?;
    let remedy: String = decode(row, "remedy")?;
    let rationale: String = decode(row, "rationale")?;
    let anchors: Value = decode(row, "anchors")?;
    let sources: Value = decode(row, "sources")?;
    let review: String = decode(row, "review")?;
    let state: String = decode(row, "state")?;
    let created: jiff::Timestamp = decode(row, "created")?;
    let updated: jiff::Timestamp = decode(row, "updated")?;
    let retired_at: Option<jiff::Timestamp> = decode(row, "retired_at")?;
    let doc = serde_json::json!({
        "audience": audience,
        "root_cause": root_cause,
        "remedy": remedy,
        "rationale": rationale,
        "anchors": anchors,
        "provenance": { "sources": sources, "review": review },
        "state": state,
        "created": Timestamp(created),
        "updated": Timestamp(updated),
        "retired_at": retired_at.map(Timestamp),
    });
    serde_json::from_value(doc).map_err(|err| corrupt(err.to_string()))
}
