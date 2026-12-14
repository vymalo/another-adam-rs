//! The [`Store`] implementation.

use super::*;

#[async_trait]
impl Store for MongoStore {
    async fn migrate(&self) -> StoreResult<()> {
        let unique = |name: &str| {
            IndexOptions::builder()
                .name(name.to_owned())
                .unique(true)
                .build()
        };
        let named = |name: &str| IndexOptions::builder().name(name.to_owned()).build();
        let run_indexes = [
            // Claiming: due runs per agent, earliest first.
            IndexModel::builder()
                .keys(doc! { "agent": 1, "sched_at": 1, "_id": 1 })
                .options(named("adam_due"))
                .build(),
            // At most one open run per conversation (see the crate docs).
            IndexModel::builder()
                .keys(doc! { "open_key": 1 })
                .options(unique(OPEN_CONVERSATION_INDEX))
                .build(),
            // Retention sweeps.
            IndexModel::builder()
                .keys(doc! { "agent": 1, "status": 1, "updated_at": 1 })
                .options(named("adam_finished"))
                .build(),
            IndexModel::builder()
                .keys(doc! { "parent_id": 1 })
                .options(named("adam_parent"))
                .build(),
            // Listing an owner's runs, newest first (`ListTasks`): an anchored prefix on
            // `conversation_id` is a range over this index, and one conversation is an equality,
            // which the index's `updated_at, _id` order then serves. A prefix is a range, so the
            // sort cannot come from the index and is a blocking one over the matching entries.
            IndexModel::builder()
                .keys(doc! { "agent": 1, "conversation_id": 1, "updated_at": -1, "_id": -1 })
                .options(named("adam_list"))
                .build(),
            // The same listing with a status filter. `status` before `conversation_id` makes it an
            // equality bound, so the index yields the runs of that status and the prefix is a
            // range inside it: a page fetches its own rows instead of every candidate (measured
            // with `explain` on MongoDB 7, 2 000 runs: 10 documents examined for a page of 10,
            // against 500 fetched to test the filter without it). A listing of **one**
            // conversation is read in index order, no sort; a **prefix** listing still sorts its
            // matches (the range breaks the order), which is the default `ListTasks` path.
            IndexModel::builder()
                .keys(doc! { "agent": 1, "status": 1, "conversation_id": 1, "updated_at": -1, "_id": -1 })
                .options(named("adam_list_status"))
                .build(),
        ];
        let journal_indexes = [IndexModel::builder()
            .keys(doc! { "run_id": 1, "seq": 1 })
            .options(named("adam_journal_run"))
            .build()];
        let push_indexes = [
            // Claiming: due configs per agent, earliest first. The run's own configs are `_id`
            // prefixed, listed by `run_id`.
            IndexModel::builder()
                .keys(doc! { "agent": 1, "state": 1, "next_attempt_at": 1 })
                .options(named("adam_push_due"))
                .build(),
            IndexModel::builder()
                .keys(doc! { "run_id": 1, "id": 1 })
                .options(named("adam_push_run"))
                .build(),
        ];
        // Schema version 5, part 1: the blob sweep asks "which blobs were written before the
        // cutoff", its reference check asks "does any run name this digest", and a purge (or a
        // lost-CAS cleanup) asks "which digests does this run name".
        // Schema version 6: the sweep reads the candidates, in `(created_at, _id)` order, from a
        // partial index that holds only the marked blobs, so its cost follows the blobs that may be
        // orphans and not every blob stored.
        let blob_indexes = [
            IndexModel::builder()
                .keys(doc! { "created_at": 1 })
                .options(named("adam_blob_gc"))
                .build(),
            IndexModel::builder()
                .keys(doc! { "gc_after": 1, "_id": 1 })
                .options(
                    mongodb::options::IndexOptions::builder()
                        .name(BLOB_CANDIDATE_INDEX.to_string())
                        .partial_filter_expression(doc! { BLOB_MARK: { "$exists": true } })
                        .build(),
                )
                .build(),
        ];
        let run_blob_indexes = [
            IndexModel::builder()
                .keys(doc! { "digest": 1 })
                .options(named("adam_run_blob_digest"))
                .build(),
            IndexModel::builder()
                .keys(doc! { "run_id": 1 })
                .options(named("adam_run_blob_run"))
                .build(),
        ];
        // Schema version 5, part 2: a generation is read by `(run, generation)` in index order, and
        // the GC asks "which generations of this run were written before the cutoff". The name is
        // new because `ensure_indexes` matches by name only: a database migrated from the earlier
        // S2a shape keeps its old `adam_body_run` index without the new keys.
        let body_indexes = [
            IndexModel::builder()
                .keys(doc! { "run_id": 1, "generation": 1, "idx": 1 })
                .options(named("adam_body_generation"))
                .build(),
            IndexModel::builder()
                .keys(doc! { "written_at": 1 })
                .options(named("adam_body_gc"))
                .build(),
        ];
        ensure_indexes(&self.runs, run_indexes).await?;
        ensure_indexes(&self.journal, journal_indexes).await?;
        ensure_indexes(&self.push, push_indexes).await?;
        ensure_indexes(&self.blobs, blob_indexes).await?;
        ensure_indexes(&self.run_blobs, run_blob_indexes).await?;
        ensure_indexes(&self.body, body_indexes).await?;
        // The earlier S2a shape indexed `commit_id`; `ensure_indexes` matches by name, so drop it
        // if it is there. A fresh database has no such index and the error is ignored.
        let _ = self.body.drop_index("adam_body_run").await;
        // Version 6: a blob stored by an earlier version has no candidate marker, so no sweep would
        // ever read it. Mark them all once, before the version is raised (a crash reruns this, and
        // the update is idempotent). A database with no version row has no blobs: version 5 wrote
        // the row in its first `migrate()`, before any blob.
        let stored = self
            .meta
            .find_one(doc! { "_id": "schema_version" })
            .await
            .map_err(classify)?;
        if let Some(stored) = stored
            && let Ok(version) = stored.get_i32("value")
            && version < 6
        {
            self.blobs
                .update_many(
                    doc! { BLOB_MARK: { "$exists": false } },
                    vec![doc! { "$set": { BLOB_MARK: "migrated", BLOB_AFTER: "$created_at" } }],
                )
                .await
                .map_err(classify)?;
        }
        self.meta
            .update_one(
                doc! { "_id": "schema_version" },
                doc! { "$setOnInsert": { "value": SCHEMA_VERSION } },
            )
            .upsert(true)
            .await
            .map_err(classify)?;
        // Raise an older version; never lower a newer one.
        self.meta
            .update_one(
                doc! { "_id": "schema_version", "value": { "$lt": SCHEMA_VERSION } },
                doc! { "$set": { "value": SCHEMA_VERSION } },
            )
            .await
            .map_err(classify)?;
        Ok(())
    }

    async fn create_run(&self, new: NewRun) -> StoreResult<RunRecord> {
        let t = now();
        let NewRun {
            id,
            agent,
            conversation_id,
            parent_id,
            status,
            state,
            wake_at,
        } = new;
        let wake_at = wake_at.map(truncate_ms);
        let state = storable_owned(state);
        let doc = doc! {
            "_id": uuid(id),
            "agent": &agent,
            "conversation_id": conversation_id.as_deref().map(Bson::from).unwrap_or(Bson::Null),
            "parent_id": parent_id.map(uuid).unwrap_or(Bson::Null),
            "status": status.as_str(),
            "state": json_to_bson(&state)?,
            "wake_at": opt_date(wake_at),
            "sched_at": opt_date(sched_at(status, wake_at, t)),
            "version": 1_i64,
            "open_key": open_key(id, &agent, conversation_id.as_deref(), status),
            "lease_owner": Bson::Null,
            "lease_until": Bson::Null,
            "lease_token": Bson::Null,
            "owner": Bson::Null,
            "created_at": date(t),
            "updated_at": date(t),
        };
        match self.runs.insert_one(&doc).await {
            Ok(_) => Ok(RunRecord {
                id,
                agent,
                conversation_id,
                parent_id,
                status,
                // The contract of `create_run`: the caller has the state it wrote.
                state: serde_json::Value::Null,
                wake_at,
                version: 1,
                created_at: t,
                updated_at: t,
            }),
            Err(err) if is_duplicate_key(&err) => {
                // The server names the violated index in the message; fall back
                // to a lookup for servers that word it differently.
                let msg = err.to_string();
                let busy = if msg.contains(OPEN_CONVERSATION_INDEX) {
                    true
                } else if msg.contains("_id_") {
                    false
                } else {
                    !self.run_exists(id).await?
                };
                if !busy {
                    Err(StoreError::AlreadyExists(id))
                } else {
                    Err(StoreError::ConversationBusy {
                        agent,
                        conversation_id: conversation_id.unwrap_or_default(),
                    })
                }
            }
            Err(err) => Err(classify(err)),
        }
    }

    async fn load_run(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id) })
            .await
            .map_err(classify)?;
        found.as_ref().map(served_from_doc).transpose()
    }

    async fn load_head(&self, id: RunId) -> StoreResult<Option<RunRecord>> {
        // One projected read: the head and the record's own fields, never the whole state. The
        // `state` member is not in the projection, so a current head costs the head's bytes and
        // nothing of a transcript a v4 run may still carry there.
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id) })
            .projection(doc! {
                "_id": 1, "agent": 1, "conversation_id": 1, "parent_id": 1, "status": 1,
                "wake_at": 1, "version": 1, "created_at": 1, "updated_at": 1,
                "head": 1, "head_version": 1
            })
            .await
            .map_err(classify)?;
        let Some(doc) = found else {
            return Ok(None);
        };
        let version = get_u64(&doc, "version")?;
        // A missing or null `head_version` is a run no commit has written a head for; a head
        // written at an older version was superseded by a commit that did not rebuild it, and is
        // stale. A `"head": null` is not a head either. Either way the whole state is served,
        // which is the rare path and pays the full document.
        let current = match doc.get("head_version") {
            None | Some(Bson::Null) => false,
            Some(_) => get_u64(&doc, "head_version")? == version,
        };
        if current && let Some(head @ Bson::Document(_)) = doc.get("head") {
            return run_from_doc_with_state(&doc, bson_to_json(head)?).map(Some);
        }
        self.load_run(id).await
    }

    async fn run_header(&self, id: RunId) -> StoreResult<Option<RunHeader>> {
        // One document, projected to the header and the lease: the state is never read.
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id) })
            .projection(doc! {
                "agent": 1, "conversation_id": 1, "parent_id": 1, "status": 1, "wake_at": 1,
                "version": 1, "created_at": 1, "updated_at": 1, "lease_until": 1
            })
            .await
            .map_err(classify)?;
        found.as_ref().map(run_header_from_doc).transpose()
    }

    async fn commit_run(
        &self,
        id: RunId,
        expected: u64,
        update: RunUpdate,
    ) -> StoreResult<RunRecord> {
        // open_key depends on agent and conversation, which never change, so read them from the
        // current document, projected to the metadata the CAS and the returned record need: a
        // commit never reads the state it is about to replace. If the CAS below fails the read was
        // pointless, but a commit that loses a race is the rare path.
        let current = self
            .commit_context(id)
            .await?
            .ok_or(StoreError::NotFound(id))?;
        let RunUpdate {
            status,
            state,
            head,
            body,
            blobs,
            wake_at,
            write_key,
        } = update;
        let write_key = write_key.map(|key| key.as_str().to_owned());
        if current.version != expected {
            // The retry of a commit that landed (K1): the next version, under this key. What it
            // wrote is read back; nothing is written again.
            if write_key.is_some()
                && current.version == expected + 1
                && write_key == current.last_write_key
            {
                let found = self
                    .runs
                    .find_one(doc! { "_id": uuid(id), "purging": { "$ne": true } })
                    .projection(doc! { "state": 0, "head": 0 })
                    .await
                    .map_err(classify)?;
                if let Some(found) = found {
                    return run_from_doc_with_state(&found, Value::Null);
                }
                return Err(StoreError::NotFound(id));
            }
            return Err(StoreError::Conflict {
                run: id,
                expected,
                actual: current.version,
            });
        }
        let t = now();
        let wake_at = wake_at.map(truncate_ms);
        let state = storable_owned(state);
        // The generation this commit writes to: a compaction names a new one, an append keeps the
        // current head's, and a run with no current head starts one.
        let current_generation = if current.head_version == Some(expected) {
            current.head.as_ref().and_then(head_body)
        } else {
            None
        };
        let mut body_plan: Option<BodyPlan> = None;
        let mut head = head;
        if let Some(body) = body {
            let BodyWrite {
                generation,
                rows,
                writer,
            } = body;
            // The rows are a transcript: index `i` is the message at `i`. A wrong index would write
            // the wrong offset while the head's `len` still matched.
            for (position, row) in rows.iter().enumerate() {
                let position = u32::try_from(position).map_err(|_| {
                    StoreError::InvalidInput("a transcript is longer than u32".into())
                })?;
                if row.idx != position {
                    return Err(StoreError::InvalidInput(format!(
                        "body row {position} has index {}",
                        row.idx
                    )));
                }
            }
            let target = generation
                .or(current_generation.map(|(generation, _)| generation))
                .unwrap_or_else(Uuid::new_v4);
            // A new generation writes the whole transcript; an append writes only the rows after
            // the head's `len`. The runtime guarantees the rows start with the old transcript.
            let start = match (generation, current_generation) {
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
            if let Some(head) = &mut head {
                set_head_body(head, target, len)?;
            }
            body_plan = Some(BodyPlan {
                generation: target,
                start,
                writer,
                rows,
                written_at: t,
            });
        }
        // Every refusal that needs no write (a state or a version that cannot be stored) comes
        // before the first one: a refused commit writes nothing.
        let mut set = doc! {
            "status": status.as_str(),
            "state": json_to_bson(&state)?,
            "wake_at": opt_date(wake_at),
            "sched_at": opt_date(sched_at(status, wake_at, t)),
            "open_key": open_key(id, &current.agent, current.conversation_id.as_deref(), status),
            "updated_at": date(t),
            "last_write_key": write_key.map_or(Bson::Null, Bson::String),
        };
        // Hoisted so the bound is visible at `expected + 1` below: a version that does not fit
        // the filter cannot reach the arithmetic.
        let expected_i = to_i64(expected, "version")?;
        if let Some(head) = head {
            let head_version = expected_i.checked_add(1).ok_or_else(|| {
                StoreError::InvalidInput(format!("version {expected} of run {id} cannot advance"))
            })?;
            set.insert("head", json_to_bson(&storable(&head))?);
            set.insert("head_version", head_version);
        }
        #[cfg(test)]
        if body_plan.is_some() {
            let hook = self.before_body_insert.with(|state| state.take());
            if let Some(BeforeCas(hook)) = hook {
                hook().await;
            }
        }
        // The rows go first, as the head that names them would: there is no multi-document
        // transaction, so a commit that loses the CAS deletes the rows its `writer` inserted. The
        // completeness check is what keeps a head from naming a generation missing a row.
        if let Some(plan) = &body_plan
            && !self.write_body_rows(id, expected, plan).await?
        {
            // A live attempt at the same expected version owns a slot with a different message:
            // this attempt's rows (if any landed) are not named by anything and go with the
            // conflict, the foreign attempt's stay. The version is read on the error path, so the
            // conflict reports where the run is now rather than echoing `expected`.
            let actual = self.version_after_a_live_conflict(id, expected).await?;
            self.delete_loser(id, Some((plan.generation, plan.writer)), &[])
                .await?;
            return match actual {
                Some(actual) => Err(StoreError::Conflict {
                    run: id,
                    expected,
                    actual,
                }),
                None => Err(StoreError::NotFound(id)),
            };
        }
        // The refs go first, as the head that names them would: there is no multi-document
        // transaction, so a commit that loses the CAS deletes them. They are ignored by every
        // reader and deleted with the run's purge.
        // What this commit added is what a refusal removes: a reference an earlier commit made
        // stays.
        //
        // **A commit never names a blob a sweep took** (the sweep-versus-commit race, no
        // transaction). All reads and writes here go to the primary (the collections' selection
        // criteria) with the store's journaled write concern, so each statement sees the ones
        // before it. The commit: (1) reads which of its digests are stored, (2) inserts its
        // references, (3) re-tokens those blobs that are candidates (`insert_run_blobs`), (4) reads
        // again that every digest stored in (1) still is. The sweep: reads a candidate and its
        // token, checks the references, deletes with the token as a condition. If the sweep's
        // delete is before (3), (4) sees the blob gone; if it is after, the token changed and the
        // delete matches nothing. Either way no run is committed naming a blob the sweep took: the
        // commit undoes its rows and references and answers a `Conflict`-class error, and the
        // caller stores the blob again (`blob_stored` is false) and retries. A digest that was not
        // stored at (1) was never uploaded (or was taken before this commit began): that stays
        // what it always was, a reference the caller answers for.
        let added = if blobs.is_empty() {
            Vec::new()
        } else {
            let stored = self.stored_among(&blobs).await?;
            let added = self.insert_run_blobs(id, &blobs, Uuid::new_v4()).await?;
            if !stored.is_empty() {
                let still: HashSet<String> = self
                    .stored_among_names(stored.iter().map(String::as_str))
                    .await?;
                if let Some(gone) = stored.iter().find(|digest| !still.contains(*digest)) {
                    self.undo_refused(id, body_plan.as_ref(), &added).await?;
                    return Err(StoreError::Backend {
                        class: ErrorClass::Conflict,
                        source: Box::new(std::io::Error::other(format!(
                            "blob {gone} was collected while run {id} committed a reference to \
                             it; store it again and retry"
                        ))),
                    });
                }
            }
            added
        };
        #[cfg(test)]
        {
            let hook = self.before_cas.with(|state| state.take());
            if let Some(BeforeCas(hook)) = hook {
                hook().await;
            }
        }
        let result = self
            .runs
            .find_one_and_update(
                doc! {
                    "_id": uuid(id),
                    "version": expected_i,
                    // A tombstoned run is being purged; it must not come back to life.
                    "purging": { "$ne": true },
                },
                doc! { "$set": set, "$inc": { "version": 1_i64 } },
            )
            .projection(doc! { "_id": 1 })
            .return_document(ReturnDocument::After)
            .await;
        match result {
            Ok(Some(_)) => {
                // The superseded generations are collected only after the CAS: a commit that lost
                // names nothing, so it has nothing to supersede.
                if let Some(plan) = body_plan {
                    let _ = self
                        .gc_body(id, plan.generation, plan.written_at - BODY_GC_GRACE)
                        .await;
                }
                Ok(RunRecord {
                    id,
                    agent: current.agent,
                    conversation_id: current.conversation_id,
                    parent_id: current.parent_id,
                    status,
                    // The contract of `commit_run`: the caller has the state it wrote.
                    state: serde_json::Value::Null,
                    wake_at,
                    version: expected + 1,
                    created_at: current.created_at,
                    updated_at: t,
                })
            }
            Ok(None) => match self.live_version(id).await? {
                None => {
                    // The run was purged between the rows/refs and the CAS: no head can ever name
                    // them, and nothing else would collect them.
                    let named = self.ref_digests(doc! { "run_id": uuid(id) }).await?;
                    self.drop_refs(doc! { "run_id": uuid(id) }, &named).await?;
                    self.body
                        .delete_many(doc! { "run_id": uuid(id) })
                        .await
                        .map_err(classify)?;
                    Err(StoreError::NotFound(id))
                }
                Some(actual) => {
                    // The loser removes its own rows and refs, but never a row or a digest the
                    // winner's head names. A commit with refs but no body (a v4 commit) cleans
                    // its refs too.
                    self.undo_refused(id, body_plan.as_ref(), &added).await?;
                    Err(StoreError::Conflict {
                        run: id,
                        expected,
                        actual,
                    })
                }
            },
            // Re-opening would give the conversation a second open run: refused, and a refused
            // write changes nothing (ADR 0094 decision 2), so the rows and refs written before
            // the CAS go, as they do for a lost one.
            Err(err) if is_duplicate_key(&err) => {
                self.undo_refused(id, body_plan.as_ref(), &added).await?;
                Err(StoreError::ConversationBusy {
                    agent: current.agent,
                    conversation_id: current.conversation_id.unwrap_or_default(),
                })
            }
            Err(err) => {
                // Any other refusal after the writes leaves them behind the same way.
                let _ = self.undo_refused(id, body_plan.as_ref(), &added).await;
                Err(classify(err))
            }
        }
    }

    async fn open_run_for_conversation(
        &self,
        agent: &str,
        conversation_id: &str,
    ) -> StoreResult<Option<RunRecord>> {
        let found = self
            .runs
            .find_one(doc! { "open_key": open_conversation_key(agent, conversation_id) })
            .await
            .map_err(classify)?;
        found.as_ref().map(served_from_doc).transpose()
    }

    async fn journal_get(&self, run: RunId, seq: u64) -> StoreResult<Option<JournalEntry>> {
        self.find_journal(run, seq).await
    }

    async fn journal_put(&self, run: RunId, entry: JournalEntry) -> StoreResult<JournalEntry> {
        let JournalEntry {
            seq,
            name,
            ok,
            payload,
            recorded_at,
            signature,
        } = entry;
        let entry = JournalEntry {
            seq,
            name,
            ok,
            payload: storable_owned(payload),
            recorded_at: truncate_ms(recorded_at),
            signature,
        };
        let id = journal_id(run, entry.seq);
        // The run is checked **before** the write, so a call for a run that is gone writes nothing,
        // and any entry found under its id is an orphan (a write that raced a purge, or one whose
        // check below was cut by a lost reply): it goes, and the answer is `NotFound`. A run is never
        // revived (its id is a v4 UUID), so an orphan never becomes legitimate, and the replay branch
        // below can trust the entry it finds: the run existed when this call looked.
        if !self.run_exists(run).await? {
            self.journal
                .delete_one(doc! { "_id": &id })
                .await
                .map_err(classify)?;
            return Err(StoreError::NotFound(run));
        }
        let doc = doc! {
            "_id": &id,
            "run_id": uuid(run),
            "seq": to_i64(entry.seq, "journal seq")?,
            "name": &entry.name,
            "ok": entry.ok,
            "payload": json_to_bson(&entry.payload)?,
            "recorded_at": date(entry.recorded_at),
            // Kept byte for byte, or `null`: the store never signs or checks it (ADR 0068).
            "signature": entry.signature.as_deref(),
        };
        // One upsert that returns what was there before: `null` means this call wrote the entry, a
        // document means an earlier writer did (their entry is the one to compare and return).
        // `$setOnInsert` writes the fields only when the entry is not stored yet, so a replay
        // changes nothing. It is not an update pipeline: a pipeline's `$cond` per field, evaluated
        // by the server on every call, cost 0.3 ms more than an insert (phase G of ADR 0094).
        let set: Document = doc
            .iter()
            .filter(|(field, _)| field.as_str() != "_id")
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect();
        let mut before = None;
        for attempt in 0..2 {
            // Two first writers of one entry can both miss and both insert; the loser gets a
            // duplicate key and goes round once more, to find the winner's document.
            match self
                .journal
                .find_one_and_update(
                    doc! { "_id": &id },
                    UpdateModifications::Document(doc! { "$setOnInsert": set.clone() }),
                )
                .upsert(true)
                .return_document(ReturnDocument::Before)
                .await
            {
                Ok(found) => {
                    before = found;
                    break;
                }
                Err(err) if attempt == 0 && is_duplicate_key(&err) => {}
                Err(err) => return Err(classify(err)),
            }
        }
        if let Some(existing) = before {
            // A replay: the run was checked above, before the write was looked for.
            return check_same_step(run, entry_from_doc(&existing)?, entry);
        }
        // The write and this check are not atomic, and the order is what makes them safe: a purge
        // tombstones the run before it deletes the journal, so either the check sees the tombstone
        // (and this call removes its own entry) or the purge's delete comes after the write.
        // A reply cut after the write leaves the entry of a live run, or the orphan of a purge, which
        // the check before the write of the retry removes.
        if !self.run_exists(run).await? {
            self.journal
                .delete_one(doc! { "_id": &id })
                .await
                .map_err(classify)?;
            return Err(StoreError::NotFound(run));
        }
        // The entry this call wrote, not a conversion of the document back.
        Ok(entry)
    }

    async fn journal_list(&self, run: RunId) -> StoreResult<Vec<JournalEntry>> {
        let docs: Vec<Document> = self
            .journal
            .find(doc! { "run_id": uuid(run) })
            .sort(doc! { "seq": 1 })
            .await
            .map_err(classify)?
            .try_collect()
            .await
            .map_err(classify)?;
        docs.iter().map(entry_from_doc).collect()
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
        let busy: Vec<Bson> = busy.iter().map(|id| uuid(*id)).collect();
        let mut claimable = doc! {
            "agent": { "$in": agents },
            "_id": { "$nin": &busy },
            "sched_at": { "$lte": date(now) },
            "$or": [ { "lease_until": Bson::Null }, { "lease_until": { "$lte": date(now) } } ],
        };
        let mut set = doc! {
            "lease_owner": worker,
            "lease_until": date(until),
        };
        match scope {
            ClaimScope::Any => {}
            ClaimScope::Pinned => {
                // A second `$or` needs `$and`. `{ owner: null }` also matches a missing field. A
                // lease that is set here has ended (the filter above), and a release clears it:
                // the owner never gave the run back, so another worker adopts it.
                claimable.insert(
                    "$and",
                    vec![doc! { "$or": [
                        { "owner": Bson::Null },
                        { "owner": worker },
                        { "lease_until": { "$ne": Bson::Null } },
                    ] }],
                );
                set.insert("owner", worker);
            }
        }
        // One `findOneAndUpdate` per run claimed: the server picks the first due run, re-checks the
        // filter under the document's lock and returns the document it leased, so two claimers can
        // never lease one run and no read-back is needed. It ends at the first `null`.
        let mut leases = Vec::new();
        for _ in 0..limit {
            let found = self
                .runs
                .find_one_and_update(claimable.clone(), doc! { "$set": &set })
                .sort(doc! { "sched_at": 1, "_id": 1 })
                .return_document(ReturnDocument::After)
                .await
                .map_err(classify)?;
            let Some(found) = found else { break };
            leases.push(Lease {
                run: served_from_doc(&found)?,
                worker: worker.to_owned(),
                until,
            });
        }
        Ok(leases)
    }

    async fn renew_lease(
        &self,
        id: RunId,
        worker: &str,
        now: Timestamp,
        ttl: Duration,
    ) -> StoreResult<bool> {
        let now = truncate_ms(now);
        let result = self
            .runs
            .update_one(
                doc! { "_id": uuid(id), "lease_owner": worker, "lease_until": { "$gt": date(now) } },
                doc! { "$set": { "lease_until": date(add_ttl(now, ttl)) } },
            )
            .await
            .map_err(classify)?;
        Ok(result.matched_count == 1)
    }

    async fn release_lease(&self, id: RunId, worker: &str) -> StoreResult<()> {
        self.runs
            .update_one(
                doc! { "_id": uuid(id), "lease_owner": worker },
                doc! { "$set": { "lease_owner": Bson::Null, "lease_until": Bson::Null, "lease_token": Bson::Null } },
            )
            .await
            .map_err(classify)?;
        Ok(())
    }

    async fn lease_until(&self, id: RunId) -> StoreResult<Option<Timestamp>> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id) })
            .projection(doc! { "lease_until": 1 })
            .await
            .map_err(classify)?;
        found.map_or(Ok(None), |d| get_date(&d, "lease_until"))
    }

    async fn list_runs(&self, query: &RunQuery) -> StoreResult<Vec<RunRecord>> {
        // `limit(0)` means "no limit" to MongoDB, and a page of none is none.
        if query.limit == 0 {
            return Ok(Vec::new());
        }
        let mut filter = run_query_filter(query);
        if let Some((at, id)) = query.after {
            let at = date(truncate_ms(at));
            filter.insert(
                "$or",
                vec![
                    doc! { "updated_at": { "$lt": at.clone() } },
                    doc! { "updated_at": at, "_id": { "$lt": uuid(id) } },
                ],
            );
        }
        let docs: Vec<Document> = self
            .runs
            .find(filter)
            .sort(doc! { "updated_at": -1, "_id": -1 })
            .limit(i64::try_from(query.limit).unwrap_or(i64::MAX))
            .await
            .map_err(classify)?
            .try_collect()
            .await
            .map_err(classify)?;
        docs.iter().map(served_from_doc).collect()
    }

    async fn activity(&self, agents: &[String], now: Timestamp) -> StoreResult<StoreActivity> {
        let at = date(now);
        // The open runs by the journal epoch they started on (ANR-1575, ADR 0076): the head's
        // `epoch`, else the state's, else 0. A value that is not an integer in `0..=u32::MAX`
        // counts as absent, like the SQL adapters' `replay_epoch` column. `$and` stops at the
        // first false operand, so a range test never runs on a non-number.
        let epoch_of = |field: &str| {
            let path = format!("${field}.epoch");
            doc! { "$cond": [
                { "$and": [
                    { "$isNumber": path.clone() },
                    { "$gte": [ path.clone(), 0 ] },
                    { "$lte": [ path.clone(), 4_294_967_295_i64 ] },
                    { "$eq": [ path.clone(), { "$trunc": path.clone() } ] },
                ] },
                { "$toLong": path },
                Bson::Null,
            ] }
        };
        // One aggregation, two facets over the agents' runs (G1: one round trip). `due`: the runs
        // under a lease, and the earliest `sched_at` of those without a live one; `$min` skips
        // `null`, and a missing `lease_until` is read as free. `epochs`: the open runs by epoch.
        let pipeline = vec![
            doc! { "$match": { "agent": { "$in": agents } } },
            doc! { "$facet": {
                "due": [
                    { "$match": { "sched_at": { "$ne": Bson::Null } } },
                    { "$group": {
                        "_id": Bson::Null,
                        "busy": { "$sum": { "$cond": [ { "$gt": [ "$lease_until", at.clone() ] }, 1, 0 ] } },
                        "next": { "$min": { "$cond": [
                            { "$lte": [ { "$ifNull": [ "$lease_until", at.clone() ] }, at ] },
                            "$sched_at",
                            Bson::Null,
                        ] } },
                    } },
                ],
                "epochs": [
                    { "$match": { "status": { "$in": ["runnable", "parked"] } } },
                    { "$group": {
                        "_id": { "$ifNull": [
                            epoch_of("head"),
                            { "$ifNull": [ epoch_of("state"), 0_i64 ] },
                        ] },
                        "runs": { "$sum": 1 },
                    } },
                ],
            } },
        ];
        let row = self
            .runs
            .aggregate(pipeline)
            .await
            .map_err(classify)?
            .try_next()
            .await
            .map_err(classify)?
            .ok_or_else(|| StoreError::Corrupt("activity returned no document".into()))?;
        let facet = |name: &str| -> StoreResult<Vec<Document>> {
            row.get_array(name)
                .map_err(|_| StoreError::Corrupt(format!("activity facet {name}")))?
                .iter()
                .map(|item| match item {
                    Bson::Document(d) => Ok(d.clone()),
                    _ => Err(StoreError::Corrupt(format!("activity facet {name}"))),
                })
                .collect()
        };
        let (busy, next_due_at) = match facet("due")?.first() {
            None => (0, None),
            Some(due) => (get_u64(due, "busy")?, get_date(due, "next")?),
        };
        let mut open_runs = std::collections::BTreeMap::new();
        for group in facet("epochs")? {
            let epoch = match group.get("_id") {
                Some(Bson::Int64(n)) => *n,
                Some(Bson::Int32(n)) => i64::from(*n),
                _ => return Err(StoreError::Corrupt("epoch group key".into())),
            };
            open_runs.insert(
                u32::try_from(epoch)
                    .map_err(|_| StoreError::Corrupt(format!("replay epoch {epoch}")))?,
                get_u64(&group, "runs")?,
            );
        }
        Ok(StoreActivity {
            busy,
            next_due_at,
            open_runs: Some(open_runs),
        })
    }

    async fn count_runs(&self, query: &RunQuery) -> StoreResult<u64> {
        self.runs
            .count_documents(run_query_filter(query))
            .await
            .map_err(classify)
    }

    async fn push_put(&self, new: NewPushConfig) -> StoreResult<PushRecord> {
        let key = push_key(new.run, &new.id);
        let t = now();
        let fresh = doc! {
            "agent": &new.agent,
            "owner": &new.owner,
            "config": json_to_bson(storable(&new.config).as_ref())?,
            "cursor": json_to_bson(storable(&new.cursor).as_ref())?,
            "state": PushState::Active.as_str(),
            "attempts": 0_i64,
            "last_error": Bson::Null,
            "next_attempt_at": date(t),
            "lease_owner": Bson::Null,
            "lease_until": Bson::Null,
            "updated_at": date(t),
        };
        // One upsert: an existing configuration is replaced and its version moves by one, a new one
        // is created at version 1 (`$inc` of a missing field). Two first puts of one id can both
        // miss and both insert; the loser gets a duplicate key and goes round once more.
        let mut stored = None;
        for attempt in 0..2 {
            match self
                .push
                .find_one_and_update(
                    doc! { "_id": &key },
                    doc! {
                        "$set": fresh.clone(),
                        "$inc": { "version": 1_i64 },
                        "$setOnInsert": {
                            "run_id": uuid(new.run),
                            "id": &new.id,
                            "created_at": date(t),
                        },
                    },
                )
                .upsert(true)
                .return_document(ReturnDocument::After)
                .await
            {
                Ok(found) => {
                    stored = found;
                    break;
                }
                Err(err) if attempt == 0 && is_duplicate_key(&err) => {}
                Err(err) => return Err(classify(err)),
            }
        }
        let stored = stored.ok_or_else(|| {
            StoreError::Corrupt(format!(
                "push config {key} neither exists nor can be created"
            ))
        })?;
        // The write and this check are not atomic, and the order is what makes them safe (the
        // purge tombstones the run before it deletes the configurations): a run that is gone or
        // being purged takes the configuration back out, so none outlives its run.
        if !self.run_exists(new.run).await? {
            self.push
                .delete_one(doc! { "_id": &key })
                .await
                .map_err(classify)?;
            return Err(StoreError::NotFound(new.run));
        }
        push_from_doc(&stored)
    }

    async fn push_list(&self, run: RunId) -> StoreResult<Vec<PushRecord>> {
        let docs: Vec<Document> = self
            .push
            .find(doc! { "run_id": uuid(run) })
            .sort(doc! { "id": 1 })
            .await
            .map_err(classify)?
            .try_collect()
            .await
            .map_err(classify)?;
        docs.iter().map(push_from_doc).collect()
    }

    async fn push_delete(&self, run: RunId, id: &str) -> StoreResult<bool> {
        let done = self
            .push
            .delete_one(doc! { "_id": push_key(run, id) })
            .await
            .map_err(classify)?;
        Ok(done.deleted_count == 1)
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
        let claimable = doc! {
            "agent": { "$in": agents },
            "state": PushState::Active.as_str(),
            "next_attempt_at": { "$lte": date(now) },
            "$or": [ { "lease_until": Bson::Null }, { "lease_until": { "$lte": date(now) } } ],
        };
        let mut claimed = Vec::new();
        for _ in 0..limit {
            // One atomic claim per document; the filter is re-checked under the document's lock,
            // so two workers never lease the same config.
            let found = self
                .push
                .find_one_and_update(
                    claimable.clone(),
                    doc! { "$set": { "lease_owner": worker, "lease_until": date(until) } },
                )
                .sort(doc! { "next_attempt_at": 1, "_id": 1 })
                .return_document(ReturnDocument::After)
                .await
                .map_err(classify)?;
            match found {
                Some(found) => claimed.push(push_from_doc(&found)?),
                None => break,
            }
        }
        Ok(claimed)
    }

    async fn push_commit(
        &self,
        run: RunId,
        id: &str,
        expected: u64,
        progress: PushProgress,
    ) -> StoreResult<PushRecord> {
        let key = push_key(run, id);
        let set = doc! {
            "state": progress.state.as_str(),
            "cursor": json_to_bson(storable(&progress.cursor).as_ref())?,
            "attempts": i64::from(progress.attempts),
            "last_error": progress.last_error.as_deref().map(Bson::from).unwrap_or(Bson::Null),
            "next_attempt_at": date(truncate_ms(progress.next_attempt_at)),
            "lease_owner": Bson::Null,
            "lease_until": Bson::Null,
            "updated_at": date(now()),
        };
        let committed = self
            .push
            .find_one_and_update(
                doc! { "_id": &key, "version": to_i64(expected, "version")? },
                doc! { "$set": set, "$inc": { "version": 1_i64 } },
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(classify)?;
        if let Some(committed) = committed {
            return push_from_doc(&committed);
        }
        let current = self
            .push
            .find_one(doc! { "_id": &key })
            .await
            .map_err(classify)?;
        match current {
            None => Err(StoreError::NotFound(run)),
            Some(current) => Err(StoreError::Conflict {
                run,
                expected,
                actual: get_u64(&current, "version")?,
            }),
        }
    }

    async fn purge_finished(&self, agent: &str, before: Timestamp) -> StoreResult<u64> {
        // `updated_at < before` at millisecond precision, rounding `before` up so
        // a sub-millisecond cutoff selects the same runs as in the other stores. The floor is
        // `truncate_ms`'s (chrono's `timestamp_millis` rule), so a cutoff before 1970 rounds the
        // same way too.
        let mut cutoff = truncate_ms(before).as_millisecond();
        if before.subsec_nanosecond() % 1_000_000 != 0 {
            cutoff += 1;
        }
        let finished = doc! {
            "agent": agent,
            "status": { "$in": ["done", "failed"] },
            "updated_at": { "$lt": Bson::DateTime(bson::DateTime::from_millis(cutoff)) },
        };
        let mut total = 0;
        loop {
            let ids = self.ids(finished.clone(), Some(PURGE_BATCH)).await?;
            if ids.is_empty() {
                // Nothing left to purge; the sweep below still runs, as it does in the other
                // stores: a call that purges no run still collects unreferenced blobs.
                break;
            }
            // 1. Tombstone. From here on commit_run treats these runs as gone, so
            //    none can be re-opened after its journal is deleted. The filter
            //    re-checks "finished", so a run re-opened since the find above is
            //    left alone.
            let mut filter = finished.clone();
            filter.insert("_id", doc! { "$in": &ids });
            self.runs
                .update_many(filter, doc! { "$set": { "purging": true } })
                .await
                .map_err(classify)?;
            let doomed = self
                .ids(doc! { "_id": { "$in": &ids }, "purging": true }, None)
                .await?;
            // 2. Journal, then 3. the run's blob references, then 4. runs. A crash between steps
            //    leaves tombstoned runs, which the next sweep picks up again.
            self.journal
                .delete_many(doc! { "run_id": { "$in": &doomed } })
                .await
                .map_err(classify)?;
            self.push
                .delete_many(doc! { "run_id": { "$in": &doomed } })
                .await
                .map_err(classify)?;
            let named = self
                .ref_digests(doc! { "run_id": { "$in": &doomed } })
                .await?;
            self.drop_refs(doc! { "run_id": { "$in": &doomed } }, &named)
                .await?;
            // The transcript goes with the run, as its journal and references do.
            self.body
                .delete_many(doc! { "run_id": { "$in": &doomed } })
                .await
                .map_err(classify)?;
            let deleted = self
                .runs
                .delete_many(doc! { "_id": { "$in": &doomed }, "purging": true })
                .await
                .map_err(classify)?;
            total += deleted.deleted_count;
            if (ids.len() as i64) < PURGE_BATCH {
                break;
            }
        }
        // The refs went with their runs; a digest no surviving run references and that was written
        // before the cutoff goes in the same sweep.
        self.sweep_blobs(before).await?;
        Ok(total)
    }

    fn keeps_bodies(&self) -> bool {
        true
    }

    async fn gc_body(
        &self,
        run: RunId,
        keep_generation: Uuid,
        before: Timestamp,
    ) -> StoreResult<u64> {
        MongoStore::gc_body(self, run, keep_generation, before).await
    }

    async fn body_list(&self, run: RunId, generation: Uuid) -> StoreResult<Vec<BodyRow>> {
        let docs: Vec<Document> = self
            .body
            .find(doc! { "run_id": uuid(run), "generation": generation_uuid(generation) })
            .sort(doc! { "idx": 1 })
            .await
            .map_err(classify)?
            .try_collect()
            .await
            .map_err(classify)?;
        docs.iter()
            .map(|doc| {
                let idx = u32::try_from(get_u64(doc, "idx")?)
                    .map_err(|_| StoreError::Corrupt("negative body index".into()))?;
                let message = bson_to_json(doc.get("message").ok_or_else(|| bad("message"))?)?;
                Ok(BodyRow { idx, message })
            })
            .collect()
    }

    fn keeps_blobs(&self) -> bool {
        true
    }

    async fn put_blob(&self, id: &BlobId, bytes: &[u8]) -> StoreResult<()> {
        // The bytes behind a digest never change, so a duplicate key is the blob that is already
        // there. But a put says "I am about to name this blob": the stored one is re-tokened and
        // made ineligible for the sweep until the cutoff passes the time of this put (`gc_after`),
        // so a sweep that read it a moment ago deletes nothing (its delete is fenced on the old
        // token) and a later one leaves it for the grace the cutoff means. `created_at` keeps
        // meaning "first written". If the sweep deleted the blob between the failed insert and the
        // update, the update matches nothing and the insert is tried again.
        for _ in 0..PUT_ATTEMPTS {
            let t = now();
            let doc = doc! {
                "_id": id.as_str(),
                "bytes": Bson::Binary(bson::Binary {
                    subtype: bson::spec::BinarySubtype::Generic,
                    bytes: bytes.to_vec(),
                }),
                "size": to_i64(bytes.len() as u64, "blob size")?,
                "created_at": date(t),
                // A blob is stored before any run names it: it starts as a sweep candidate.
                BLOB_MARK: mark_token(),
                BLOB_AFTER: date(t),
            };
            match self.blobs.insert_one(&doc).await {
                Ok(_) => return Ok(()),
                Err(err) if is_duplicate_key(&err) => {
                    let touched = self
                        .blobs
                        .update_one(
                            doc! { "_id": id.as_str() },
                            doc! { "$set": { BLOB_MARK: mark_token(), BLOB_AFTER: date(t) } },
                        )
                        .await
                        .map_err(classify)?;
                    if touched.matched_count > 0 {
                        return Ok(());
                    }
                }
                Err(err) => return Err(classify(err)),
            }
        }
        Err(StoreError::Backend {
            class: ErrorClass::Conflict,
            source: Box::new(std::io::Error::other(format!(
                "blob {id} was deleted by a sweep again and again while it was stored"
            ))),
        })
    }

    async fn blob_stored(&self, id: &BlobId) -> StoreResult<bool> {
        let found = self
            .blobs
            .find_one(doc! { "_id": id.as_str() })
            .projection(doc! { "_id": 1 })
            .await
            .map_err(classify)?;
        Ok(found.is_some())
    }

    async fn get_blob(&self, id: &BlobId) -> StoreResult<Option<Vec<u8>>> {
        let found = self
            .blobs
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(classify)?;
        match found.as_ref().and_then(|doc| doc.get("bytes")) {
            None => Ok(None),
            Some(Bson::Binary(binary)) => Ok(Some(binary.bytes.clone())),
            Some(_) => Err(StoreError::Corrupt(format!(
                "blob {id} has no binary `bytes`"
            ))),
        }
    }

    async fn purge_blobs(&self, before: Timestamp) -> StoreResult<u64> {
        self.sweep_blobs(before).await
    }
}
