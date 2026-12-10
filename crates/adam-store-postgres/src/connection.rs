//! The pool, the connection wrapper, the constructors, the migration and the pool's numbers.

use super::*;

/// The transcript length (`body.len`) this store last wrote or read for a run, so a commit sends
/// only the rows after it. **A hint, never a fact**: the commit function computes the real start
/// under the run's lock and refuses a hint that is too high (`need_rows`), so a stale or missing
/// entry costs bytes, never correctness. Bounded: a full map is emptied.
#[derive(Clone, Debug, Default)]
pub(super) struct BodyHints(Arc<Cell<std::collections::HashMap<Uuid, usize>>>);

impl BodyHints {
    const MAX: usize = 4096;

    pub(super) fn get(&self, run: Uuid) -> Option<usize> {
        self.0.read(|state| state.get(&run).copied())
    }

    pub(super) fn set(&self, run: Uuid, len: usize) {
        self.0.with(|map| {
            if map.len() >= Self::MAX && !map.contains_key(&run) {
                map.clear();
            }
            map.insert(run, len);
        })
    }

    pub(super) fn forget(&self, run: Uuid) {
        self.0.with(|state| state.remove(&run));
    }

    /// Learn from a record a reader was served: a head names `body.len`.
    pub(super) fn learn(&self, record: &RunRecord) {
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
pub(super) struct Conn {
    pub(super) object: Object,
    pub(super) timeout_ms: u64,
}

impl std::ops::Deref for Conn {
    type Target = ClientWrapper;
    fn deref(&self) -> &ClientWrapper {
        &self.object
    }
}

impl Conn {
    /// Open a transaction with the statement timeout set for it.
    pub(super) async fn transaction(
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

    pub(super) async fn query_one(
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

    pub(super) async fn query_opt(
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

    pub(super) async fn query(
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

    pub(super) async fn execute(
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
    pub(super) fn connect_lazy_with_pool_size(
        url: &str,
        max_connections: u32,
    ) -> StoreResult<Self> {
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

    pub(super) async fn conn(&self) -> StoreResult<Conn> {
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

    pub(super) fn build(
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
    pub(super) async fn migrate_locked(&self, client: &mut ClientWrapper) -> StoreResult<()> {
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
    pub(super) async fn upgrade_listing_index(
        &self,
        client: &mut ClientWrapper,
    ) -> StoreResult<()> {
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
    pub(super) async fn upgrade_blobs(&self, client: &mut ClientWrapper) -> StoreResult<()> {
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
    pub(super) async fn upgrade_body(&self, client: &mut ClientWrapper) -> StoreResult<()> {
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

    pub(super) fn map_write_err(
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
    pub(super) fn map_write_code(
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
