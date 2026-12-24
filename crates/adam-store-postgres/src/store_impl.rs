//! The [`Store`] implementation and what it calls.

use super::*;

impl PgStore {
    /// [`Store::migrate`] against a floor of the caller's: the tests raise it above the server's
    /// own version to see a refusal on the one server CI runs.
    pub(super) async fn migrate_with_floor(&self, floor: i32) -> StoreResult<()> {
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
        let busy: i64 = decode(&row, "busy")?;
        Ok(StoreActivity {
            busy: u64::try_from(busy)
                .map_err(|_| StoreError::Corrupt(format!("negative count {busy}")))?,
            next_due_at: opt_time(&row, "next_due_at")?,
        })
    }

    async fn open_runs_by_epoch(
        &self,
        agents: &[String],
    ) -> StoreResult<Option<std::collections::BTreeMap<u32, u64>>> {
        let mut client = self.conn().await?;
        let stmt = client
            .prepare_cached(&self.sql.activity_epochs)
            .await
            .map_err(classify)?;
        let rows = client.query(&stmt, &[&agents]).await.map_err(classify)?;
        // One row for each epoch with open runs, none when no run is open.
        let mut open_runs = std::collections::BTreeMap::new();
        for row in &rows {
            let epoch: i64 = decode(row, "replay_epoch")?;
            let open: i64 = decode(row, "open_runs")?;
            open_runs.insert(
                u32::try_from(epoch)
                    .map_err(|_| StoreError::Corrupt(format!("replay epoch {epoch}")))?,
                u64::try_from(open)
                    .map_err(|_| StoreError::Corrupt(format!("negative count {open}")))?,
            );
        }
        Ok(Some(open_runs))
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
    pub(super) async fn sweep_blobs(
        &self,
        client: &mut Conn,
        before: Timestamp,
    ) -> StoreResult<u64> {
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
    pub(super) fn recorded_write_error(
        &self,
        recorded: &queued::RecordedError,
        call: Call<'_>,
    ) -> StoreError {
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
    pub(super) async fn recorded_commit_error(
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
    pub(super) async fn commit_error(
        &self,
        err: tokio_postgres::Error,
        id: RunId,
    ) -> StoreResult<StoreError> {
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
