//! [`PgShelfRows`]: an agent's own L1 as rows of the PostgreSQL it keeps its runs in, behind the
//! `memory` feature. The rules are [`RowSiMemory`](adam_memory::RowSiMemory)'s; this holds SQL alone.
//!
//! One table, `<prefix>si_memory`, keyed by the scope's digest and the row's name. A change is one
//! transaction under an advisory lock of the scope: it reads the scope's rows, runs the memory's
//! pure rule and writes. So replicas of one agent write one scope in turn. The row of the empty
//! scope is this L1's id.
//!
//! [`PgShelfRows::migrate`] creates the table, idempotently. It is not part of
//! [`PgStore::migrate`](crate::PgStore) and does not move the store's schema version.

use std::sync::Arc;

use adam_core::StoreResult;
use adam_memory::{
    MemoryError, MemoryResult, RowSiMemory, RowWork, RowWrite, Settings, ShelfRow, ShelfRows,
};
use adam_postgres::{PgConfig, classify, classify_pool};
use async_trait::async_trait;
use deadpool_postgres::Pool;
use serde_json::Value;
use tokio_postgres::Row;

use crate::{DEFAULT_POOL_SIZE, check_table_prefix, migrate_lock_key};

/// The scope no memory has, and the name of its one row.
const OWN: &str = "";
const ORIGIN: &str = "origin";

#[derive(Clone, Debug)]
struct SiSql {
    migrate_lock: String,
    migrate: Arc<str>,
    lock_migrate: Arc<str>,
    lock_scope: Arc<str>,
    read: Arc<str>,
    keep: Arc<str>,
    put: Arc<str>,
    remove: Arc<str>,
    one_of_each: Arc<str>,
}

impl SiSql {
    fn new(p: &str) -> Self {
        let t = format!("{p}si_memory");
        Self {
            migrate_lock: migrate_lock_key(p),
            migrate: Arc::from(format!(
                "CREATE TABLE IF NOT EXISTS {t} (
                    scope TEXT  NOT NULL COLLATE \"C\",
                    name  TEXT  NOT NULL COLLATE \"C\",
                    doc   JSONB NOT NULL,
                    CONSTRAINT {p}si_memory_pkey PRIMARY KEY (scope, name)
                )"
            )),
            lock_migrate: Arc::from("SELECT pg_advisory_xact_lock(hashtext($1))"),
            lock_scope: Arc::from(format!(
                "SELECT pg_advisory_xact_lock(hashtextextended('{t}' || chr(31) || $1, 0))"
            )),
            read: Arc::from(format!("SELECT name, doc FROM {t} WHERE scope = $1")),
            keep: Arc::from(format!(
                "INSERT INTO {t} (scope, name, doc) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING"
            )),
            put: Arc::from(format!(
                "INSERT INTO {t} AS s (scope, name, doc) VALUES ($1, $2, $3)
                 ON CONFLICT (scope, name) DO UPDATE SET doc = EXCLUDED.doc"
            )),
            remove: Arc::from(format!("DELETE FROM {t} WHERE scope = $1 AND name = $2")),
            one_of_each: Arc::from(format!(
                "SELECT DISTINCT ON (scope) name, doc FROM {t}
                 WHERE starts_with(name, $1) ORDER BY scope, name"
            )),
        }
    }
}

/// The rows of one agent's L1 in PostgreSQL.
#[derive(Clone, Debug)]
pub struct PgShelfRows {
    pool: Pool,
    sql: SiSql,
}

impl PgShelfRows {
    /// Connect with a pool of [`DEFAULT_POOL_SIZE`] connections, and create the table.
    ///
    /// # Errors
    ///
    /// Those of [`PgMemory::connect`](crate::PgMemory::connect) and of [`migrate`](Self::migrate).
    pub async fn connect(url: &str) -> StoreResult<Self> {
        let pool = PgConfig::parse(url)?.pool(DEFAULT_POOL_SIZE as usize)?;
        let rows = Self::from_pool(pool);
        rows.migrate().await?;
        Ok(rows)
    }

    /// Use an existing pool (table prefix `adam_`). Opens no connection.
    #[must_use]
    pub fn from_pool(pool: Pool) -> Self {
        Self {
            pool,
            sql: SiSql::new("adam_"),
        }
    }

    /// Use a different table-name prefix, by the rule of
    /// [`PgStore::with_table_prefix`](crate::PgStore).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidInput`](adam_core::StoreError::InvalidInput) on a prefix that rule refuses.
    pub fn with_table_prefix(mut self, prefix: &str) -> StoreResult<Self> {
        check_table_prefix(prefix)?;
        self.sql = SiSql::new(prefix);
        Ok(self)
    }

    /// The L1 over these rows.
    #[must_use]
    pub fn memory(self, settings: Settings) -> RowSiMemory<Self> {
        RowSiMemory::new(self, settings)
    }

    /// Create `<prefix>si_memory` when it is missing.
    ///
    /// # Errors
    ///
    /// [`StoreError`](adam_core::StoreError) with the driver's class.
    pub async fn migrate(&self) -> StoreResult<()> {
        let mut client = self.pool.get().await.map_err(classify_pool)?;
        let tx = client.transaction().await.map_err(classify)?;
        tx.execute(&*self.sql.lock_migrate, &[&self.sql.migrate_lock])
            .await
            .map_err(classify)?;
        tx.batch_execute(&self.sql.migrate)
            .await
            .map_err(classify)?;
        tx.commit().await.map_err(classify)
    }
}

fn row_of(row: &Row) -> MemoryResult<ShelfRow> {
    let corrupt = |error: tokio_postgres::Error| MemoryError::Corrupt {
        path: "si_memory".to_owned(),
        reason: error.to_string(),
    };
    Ok(ShelfRow {
        name: row.try_get("name").map_err(corrupt)?,
        doc: row.try_get("doc").map_err(corrupt)?,
    })
}

#[async_trait]
impl ShelfRows for PgShelfRows {
    async fn origin(&self, candidate: &str) -> MemoryResult<String> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let candidate = Value::from(candidate);
        let keep = client
            .prepare_cached(&self.sql.keep)
            .await
            .map_err(MemoryError::backend)?;
        client
            .execute(&keep, &[&OWN, &ORIGIN, &candidate])
            .await
            .map_err(MemoryError::backend)?;
        let kept = self.read(OWN).await?;
        kept.iter()
            .find_map(|row| row.doc.as_str())
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| MemoryError::Corrupt {
                path: "si_memory".to_owned(),
                reason: "it has no id of its own".to_owned(),
            })
    }

    async fn read(&self, scope: &str) -> MemoryResult<Vec<ShelfRow>> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let read = client
            .prepare_cached(&self.sql.read)
            .await
            .map_err(MemoryError::backend)?;
        let rows = client
            .query(&read, &[&scope])
            .await
            .map_err(MemoryError::backend)?;
        rows.iter().map(row_of).collect()
    }

    async fn change(&self, scope: &str, work: &mut RowWork<'_>) -> MemoryResult<()> {
        let mut client = self.pool.get().await.map_err(MemoryError::backend)?;
        let tx = client.transaction().await.map_err(MemoryError::backend)?;
        // The lock is a statement of its own: the read after it sees what the last holder committed.
        let lock = tx
            .prepare_cached(&self.sql.lock_scope)
            .await
            .map_err(MemoryError::backend)?;
        tx.execute(&lock, &[&scope])
            .await
            .map_err(MemoryError::backend)?;
        let read = tx
            .prepare_cached(&self.sql.read)
            .await
            .map_err(MemoryError::backend)?;
        let rows = tx
            .query(&read, &[&scope])
            .await
            .map_err(MemoryError::backend)?;
        // A refusal drops the transaction, which rolls it back.
        let writes = work(rows.iter().map(row_of).collect::<MemoryResult<_>>()?)?;
        for write in &writes {
            match write {
                RowWrite::Put(ShelfRow { name, doc }) => {
                    let put = tx
                        .prepare_cached(&self.sql.put)
                        .await
                        .map_err(MemoryError::backend)?;
                    tx.execute(&put, &[&scope, name, doc])
                        .await
                        .map_err(MemoryError::backend)?;
                }
                RowWrite::Remove(name) => {
                    let remove = tx
                        .prepare_cached(&self.sql.remove)
                        .await
                        .map_err(MemoryError::backend)?;
                    tx.execute(&remove, &[&scope, name])
                        .await
                        .map_err(MemoryError::backend)?;
                }
            }
        }
        tx.commit().await.map_err(MemoryError::backend)
    }

    async fn one_of_each(&self, starts_with: &str) -> MemoryResult<Vec<ShelfRow>> {
        let client = self.pool.get().await.map_err(MemoryError::backend)?;
        let stmt = client
            .prepare_cached(&self.sql.one_of_each)
            .await
            .map_err(MemoryError::backend)?;
        let rows = client
            .query(&stmt, &[&starts_with])
            .await
            .map_err(MemoryError::backend)?;
        rows.iter().map(row_of).collect()
    }
}
