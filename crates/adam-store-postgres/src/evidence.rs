//! [`PgEvidence`]: the PostgreSQL adapter of adam-memory's L2 [`Evidence`] port (ADR 0093 decision
//! 3), behind the `memory` feature.
//!
//! One table, `<prefix>memory_evidence`, keyed by the configured scope, the promotion id and the
//! opaque label of the L1 scope that filed the record. The record itself is stored as one `JSONB`
//! document (`EvidenceRecord`'s own serde), so a timestamp keeps its nanoseconds and the
//! adapter and the in-process reference answer the same record. The rules (scope, scrub, marker,
//! address check, consistency) are [`prepare_evidence`]'s, the call every adapter makes.
//!
//! * `submit` is one call of the function `<prefix>memory_evidence_submit`: it takes an advisory
//!   lock on the scope, refuses a **new** key when the scope already holds `records_per_scope`
//!   records, and otherwise upserts, so a second submission replaces the first and sixteen writers
//!   stay within the bound.
//! * `gather` reads the scope's rows and filters on `last_observed` in Rust, so the comparison is
//!   exact to the nanosecond and the order is [`sort_evidence_freshest_first`]'s.
//!
//! The table and the function are created by [`PgEvidence::migrate`], idempotently and under the
//! migrate advisory-lock key. They are **not** part of [`PgStore::migrate`](crate::PgStore) and do
//! not move the store's schema version: a deployment that promotes calls `migrate` at startup, as
//! it does for [`PgMemory`](crate::PgMemory).

use std::sync::Arc;

use adam_core::StoreResult;
use adam_core::time::Timestamp;
use adam_memory::{
    Evidence, EvidenceDraft, EvidenceRecord, EvidenceSettings, MemoryError, MemoryResult,
    MemoryScope, prepare_evidence, sort_evidence_freshest_first,
};
use adam_postgres::{PgConfig, classify, classify_pool};
use async_trait::async_trait;
use deadpool_postgres::Pool;
use serde_json::Value;

use crate::{DEFAULT_POOL_SIZE, check_table_prefix, migrate_lock_key};

/// What a stored value that breaks the port's rules is reported under.
const CORRUPT_PATH: &str = "memory_evidence";

#[derive(Clone, Debug)]
struct EvSql {
    migrate_lock: String,
    migrate: Vec<Arc<str>>,
    lock_migrate: Arc<str>,
    submit: Arc<str>,
    gather: Arc<str>,
}

impl EvSql {
    fn new(p: &str) -> Self {
        let t = format!("{p}memory_evidence");
        let ddl = [
            format!(
                "CREATE TABLE IF NOT EXISTS {t} (
                    scope        TEXT  NOT NULL,
                    promotion_id TEXT  NOT NULL COLLATE \"C\",
                    l1_scope     TEXT  NOT NULL COLLATE \"C\",
                    record       JSONB NOT NULL,
                    CONSTRAINT {p}memory_evidence_pkey PRIMARY KEY (scope, promotion_id, l1_scope)
                )"
            ),
            // `submit`: one scope's records are bounded, refused for a new key, replaced for a
            // known one. The lock is the scope's alone (and not the lessons' lock).
            format!(
                "CREATE OR REPLACE FUNCTION {p}memory_evidence_submit(
                     in_scope text, in_promotion text, in_l1 text, in_record jsonb, in_limit bigint)
                 RETURNS text
                 LANGUAGE plpgsql VOLATILE
                 SET search_path FROM CURRENT
                 AS $fn$
                 DECLARE
                     v_count bigint;
                     v_known boolean;
                 BEGIN
                     PERFORM pg_advisory_xact_lock(
                         hashtextextended('evidence' || chr(31) || in_scope, 0));
                     SELECT count(*), COALESCE(bool_or(e.promotion_id = in_promotion AND e.l1_scope = in_l1), false)
                       INTO v_count, v_known
                       FROM {t} e WHERE e.scope = in_scope;
                     IF NOT v_known AND v_count >= in_limit THEN
                         RETURN 'full';
                     END IF;
                     INSERT INTO {t} AS e (scope, promotion_id, l1_scope, record)
                     VALUES (in_scope, in_promotion, in_l1, in_record)
                     ON CONFLICT (scope, promotion_id, l1_scope) DO UPDATE SET record = EXCLUDED.record;
                     RETURN 'ok';
                 END
                 $fn$"
            ),
        ];
        Self {
            migrate_lock: migrate_lock_key(p),
            migrate: ddl.into_iter().map(Arc::from).collect(),
            lock_migrate: Arc::from("SELECT pg_advisory_xact_lock(hashtext($1))"),
            submit: Arc::from(format!(
                "SELECT {p}memory_evidence_submit($1, $2, $3, $4, $5)"
            )),
            gather: Arc::from(format!("SELECT record FROM {t} WHERE scope = $1")),
        }
    }
}

/// An [`Evidence`] on PostgreSQL: one configured [`MemoryScope`], one table.
///
/// Built with [`PgEvidence::connect`] or [`PgEvidence::from_pool`]; call [`migrate`](Self::migrate)
/// before first use. Every call awaits the pool directly; the adapter owns no runtime.
#[derive(Debug)]
pub struct PgEvidence {
    pool: Pool,
    sql: EvSql,
    settings: EvidenceSettings,
    scope: MemoryScope,
}

impl PgEvidence {
    /// Connect with a pool of [`DEFAULT_POOL_SIZE`] connections and open one now, so a database
    /// that does not answer fails here.
    ///
    /// # Errors
    ///
    /// As [`PgMemory::connect`](crate::PgMemory::connect).
    pub async fn connect(
        url: &str,
        settings: EvidenceSettings,
        scope: MemoryScope,
    ) -> StoreResult<Self> {
        let config = PgConfig::parse(url)?;
        let pool = config.pool(DEFAULT_POOL_SIZE as usize)?;
        let evidence = Self::from_pool(pool, settings, scope);
        let client = evidence.pool.get().await.map_err(classify_pool)?;
        let stmt = client.prepare_cached("SELECT 1").await.map_err(classify)?;
        client.query_one(&stmt, &[]).await.map_err(classify)?;
        Ok(evidence)
    }

    /// Use an existing pool (default table prefix `adam_`). Opens no connection.
    #[must_use]
    pub fn from_pool(pool: Pool, settings: EvidenceSettings, scope: MemoryScope) -> Self {
        Self {
            pool,
            sql: EvSql::new("adam_"),
            settings,
            scope,
        }
    }

    /// Use a different table-name prefix (default `adam_`), the rule of
    /// [`PgStore::with_table_prefix`](crate::PgStore).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`](adam_core::StoreError::InvalidInput) for a prefix that is not
    /// `[a-z0-9_]`, at most 40 characters and starting with a letter or underscore.
    pub fn with_table_prefix(mut self, prefix: &str) -> StoreResult<Self> {
        check_table_prefix(prefix)?;
        self.sql = EvSql::new(prefix);
        Ok(self)
    }

    /// The scope it is configured with.
    #[must_use]
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }

    /// Create the table and the function, idempotently, under the migrate advisory lock of the
    /// prefix, without touching the store's `meta` version row.
    ///
    /// # Errors
    ///
    /// [`StoreError`](adam_core::StoreError) with the driver's class: a connection loss is
    /// `Transient`, a rejected statement `Internal`.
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
}

fn corrupt(reason: String) -> MemoryError {
    MemoryError::Corrupt {
        path: CORRUPT_PATH.to_owned(),
        reason,
    }
}

#[async_trait]
impl Evidence for PgEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        self.scope.validate()?;
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        let limit = self.settings.limits.records_per_scope;
        let limit_sql = i64::try_from(limit).unwrap_or(i64::MAX);
        let doc = serde_json::to_value(&record).map_err(|error| corrupt(error.to_string()))?;
        let scope = self.scope.as_str().to_owned();
        let promotion = record.promotion_id.as_str().to_owned();
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let stmt = client
            .prepare_cached(&self.sql.submit)
            .await
            .map_err(MemoryError::backend)?;
        let row = client
            .query_one(
                &stmt,
                &[&scope, &promotion, &record.l1_scope, &doc, &limit_sql],
            )
            .await
            .map_err(MemoryError::backend)?;
        let outcome: String = row.try_get(0).map_err(|error| corrupt(error.to_string()))?;
        match outcome.as_str() {
            "ok" => Ok(record),
            "full" => Err(MemoryError::EvidenceFull { limit }),
            other => Err(corrupt(format!(
                "memory_evidence_submit answered the unknown outcome {other:?}"
            ))),
        }
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        let scope = self.scope.as_str().to_owned();
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let stmt = client
            .prepare_cached(&self.sql.gather)
            .await
            .map_err(MemoryError::backend)?;
        let rows = client
            .query(&stmt, &[&scope])
            .await
            .map_err(MemoryError::backend)?;
        let mut records = Vec::with_capacity(rows.len());
        for row in &rows {
            let doc: Value = row.try_get(0).map_err(|error| corrupt(error.to_string()))?;
            let record: EvidenceRecord =
                serde_json::from_value(doc).map_err(|error| corrupt(error.to_string()))?;
            if record.last_observed >= since {
                records.push(record);
            }
        }
        sort_evidence_freshest_first(&mut records);
        Ok(records)
    }
}
