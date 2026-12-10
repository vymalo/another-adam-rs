//! The body and blob sweeps, and the marking they read.

use super::*;

/// How many digests one marking statement names.
pub(super) const MARK_CHUNK: usize = 1000;

/// How many times `put_blob` retries when a sweep removes the blob it found stored.
pub(super) const PUT_ATTEMPTS: usize = 5;

/// A fresh candidate token. Unique per marking, so a sweep that read a blob before a later marking
/// can tell it changed.
pub(super) fn mark_token() -> String {
    Uuid::new_v4().to_string()
}

// ---------------------------------------------------------------------------
// Encoding helpers

impl MongoStore {
    /// Take back what a refused commit wrote before its compare-and-set: the rows of its `writer`
    /// and the references it added, never what the current head names. Nothing is written for a
    /// commit that carried no rows and no new reference, so a refusal of that kind costs nothing.
    pub(super) async fn undo_refused(
        &self,
        id: RunId,
        plan: Option<&BodyPlan>,
        added: &[(String, BlobId)],
    ) -> StoreResult<()> {
        match plan {
            Some(plan) => {
                self.delete_loser(id, Some((plan.generation, plan.writer)), added)
                    .await
            }
            None if !added.is_empty() => self.delete_loser(id, None, added).await,
            None => Ok(()),
        }
    }

    /// Delete the rows a losing commit inserted (its `writer`), and the references it added,
    /// except what the current head names. The head is read whether or not it is current: in the
    /// expand release its artifacts still name the state's file bytes, and its `body` names the
    /// generation the state's transcript was last split into.
    pub(super) async fn delete_loser(
        &self,
        id: RunId,
        rows: Option<(Uuid, Uuid)>,
        refs: &[(String, BlobId)],
    ) -> StoreResult<()> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id) })
            .projection(doc! { "head": 1 })
            .await
            .map_err(classify)?;
        let (keep_len, keep_digests) = match found.as_ref().and_then(|doc| doc.get("head")) {
            None | Some(Bson::Null) => (0, HashSet::new()),
            Some(head) => {
                let head = bson_to_json(head)?;
                let keep_len = rows
                    .and_then(|(generation, _)| {
                        head_body(&head)
                            .filter(|(named, _)| *named == generation)
                            .map(|(_, len)| len)
                    })
                    .unwrap_or(0);
                (keep_len, head_digests(&head))
            }
        };
        if let Some((generation, writer)) = rows {
            self.body
                .delete_many(doc! {
                    "run_id": uuid(id),
                    "generation": generation_uuid(generation),
                    "writer": generation_uuid(writer),
                    "idx": { "$gte": i64::from(keep_len) },
                })
                .await
                .map_err(classify)?;
        }
        let doomed: Vec<&str> = refs
            .iter()
            .filter(|(_, digest)| !keep_digests.contains(digest))
            .map(|(id, _)| id.as_str())
            .collect();
        if !doomed.is_empty() {
            let digests: Vec<String> = refs
                .iter()
                .filter(|(_, digest)| !keep_digests.contains(digest))
                .map(|(_, digest)| digest.as_str().to_owned())
                .collect();
            self.drop_refs(doc! { "_id": { "$in": doomed } }, &digests)
                .await?;
        }
        Ok(())
    }

    /// Write the transcript rows of one commit before its CAS.
    ///
    /// Returns `Ok(true)` when every row of the attempted range is in place — inserted by this
    /// attempt, or an identical row another attempt wrote (adopted) — and `Ok(false)` when a
    /// **live** attempt at the same version owns a slot with a different message: the caller
    /// answers `Conflict` and deletes this attempt's rows.
    ///
    /// A duplicate key is not always a live race. The rows are keyed `(run, generation, idx)`, and
    /// an attempt that died between its insert and its CAS leaves its rows behind with the head
    /// unchanged; two attempts at the same version then collide on the same `_id`s for ever.
    /// Content decides: an identical row is adopted (a deterministic re-run of the same transcript
    /// makes progress), and a differing row older than [`BODY_ORPHAN_GRACE`] belongs to an attempt
    /// whose lease has long expired, so it is deleted and the insert is retried once. A differing
    /// row younger than the grace belongs to a live attempt and stays a `Conflict`.
    pub(super) async fn write_body_rows(
        &self,
        id: RunId,
        expected: u64,
        plan: &BodyPlan,
    ) -> StoreResult<bool> {
        let BodyPlan {
            generation,
            start,
            writer,
            rows,
            written_at,
        } = plan;
        let (generation, start, writer, written_at) = (*generation, *start, *writer, *written_at);
        let docs = rows
            .iter()
            .skip(start)
            .map(|row| body_doc(id, generation, writer, row, written_at))
            .collect::<StoreResult<Vec<_>>>()?;
        if docs.is_empty() {
            return Ok(true);
        }
        let count = docs.len();
        let from = i64::try_from(start)
            .map_err(|_| StoreError::InvalidInput("body start exceeds i64".into()))?;
        let to = i64::try_from(rows.len())
            .map_err(|_| StoreError::InvalidInput("a transcript is longer than i64".into()))?;
        // One retry: the first pass may collect an orphaned attempt's rows and insert again. A
        // second duplicate is a live attempt (or an insert that cannot be completed), never a
        // third pass.
        for pass in 0..2 {
            match self.body.insert_many(&docs).ordered(false).await {
                Ok(result) => {
                    if !body_insert_is_complete(result.inserted_ids.len(), 0, count) {
                        return Err(StoreError::Corrupt(format!(
                            "body generation {generation} of run {id}: only {} of {count} rows landed",
                            result.inserted_ids.len()
                        )));
                    }
                    return Ok(true);
                }
                Err(err) => {
                    let Some((inserted, duplicates)) = body_insert_counts(&err, count) else {
                        return Err(classify(err));
                    };
                    if !body_insert_is_complete(inserted, duplicates, count) {
                        return Err(classify(err));
                    }
                    // Every failure is a row that is already there. Whose, and is it the same
                    // message this attempt would write?
                    let foreign: Vec<Document> = self
                        .body
                        .find(doc! {
                            "run_id": uuid(id),
                            "generation": generation_uuid(generation),
                            "idx": { "$gte": from, "$lt": to },
                            "writer": { "$ne": generation_uuid(writer) },
                        })
                        .projection(doc! { "idx": 1, "message": 1, "written_at": 1 })
                        .await
                        .map_err(classify)?
                        .try_collect()
                        .await
                        .map_err(classify)?;
                    if foreign.is_empty() {
                        // Every duplicate is this attempt's own row: a retry after a transient
                        // error, before the CAS.
                        return Ok(true);
                    }
                    if foreign.iter().all(|row| foreign_row_matches(row, rows)) {
                        // Another attempt wrote the same messages at these slots: adopting them
                        // is indistinguishable from our own rows, and the CAS decides whose head
                        // names them.
                        return Ok(true);
                    }
                    let cutoff = written_at - BODY_ORPHAN_GRACE;
                    let mut orphaned = true;
                    for row in &foreign {
                        let at = get_date(row, "written_at")?.ok_or_else(|| bad("written_at"))?;
                        if at >= cutoff {
                            orphaned = false;
                            break;
                        }
                    }
                    // A live attempt wrote a different message at a slot this commit needs. After
                    // one collection, a second collision is a live attempt too: stop.
                    if pass > 0 || !orphaned {
                        return Ok(false);
                    }
                    // The run may have advanced while this attempt was inserting: a winner's head
                    // can name rows at these slots, and a row the head names is never collected.
                    // A winner that commits after this read writes fresh rows, so the delete below
                    // cannot take them.
                    if self.live_version(id).await? != Some(expected) {
                        return Ok(false);
                    }
                    self.body
                        .delete_many(doc! {
                            "run_id": uuid(id),
                            "generation": generation_uuid(generation),
                            "idx": { "$gte": from, "$lt": to },
                            "writer": { "$ne": generation_uuid(writer) },
                            "written_at": { "$lt": date(cutoff) },
                        })
                        .await
                        .map_err(classify)?;
                }
            }
        }
        Ok(false)
    }

    /// Delete the body generations of `run` other than `keep_generation` that were written before
    /// `before`, and return how many rows went. The generation the run's head names is never
    /// collected, however old it is and whatever `keep_generation` says; a superseded one is
    /// collected by the next commit of the run, with a one-hour grace.
    ///
    /// Exposed so a test (or an operator) can collect with an explicit cutoff: the grace is a
    /// constant of the commit path, not a value a caller has to guess.
    pub async fn gc_body(
        &self,
        run: RunId,
        keep_generation: Uuid,
        before: Timestamp,
    ) -> StoreResult<u64> {
        // The generation the run's head names is never collected, whatever `keep_generation` is:
        // a head must not name rows that are gone (an append after it would write nothing and
        // succeed). The head is read first: the document that names a generation is the run's.
        let head = self
            .runs
            .find_one(doc! { "_id": uuid(run) })
            .projection(doc! { "head": 1 })
            .await
            .map_err(classify)?;
        let mut keep = vec![generation_uuid(keep_generation)];
        if let Some(Bson::Document(head)) = head.as_ref().and_then(|d| d.get("head"))
            && let Some((named, _)) = head_body(&bson_to_json(&Bson::Document(head.clone()))?)
        {
            keep.push(generation_uuid(named));
        }
        let deleted = self
            .body
            .delete_many(doc! {
                "run_id": uuid(run),
                "generation": { "$nin": keep },
                "written_at": { "$lt": date(before) },
            })
            .await
            .map_err(classify)?;
        Ok(deleted.deleted_count)
    }

    /// Delete unreferenced blobs written before `before`, in batches; returns how many.
    ///
    /// **The sweep reads the candidates, not every blob** (schema version 6). A blob is a
    /// *candidate* while its document carries the marker `gc` (a token): it is marked when it is
    /// stored (no run names it yet) and whenever a reference to it goes away (a purge, a lost
    /// commit's cleanup), and the sweep clears the marker of a candidate it finds a run still
    /// names. So the unreferenced blobs are always among the candidates, and a sweep costs what
    /// the candidates cost, not what the database holds (nightly deep run, issue #784: the cost of
    /// a sweep followed every blob stored, a deep MongoDB run took over 54 minutes).
    ///
    /// Candidates eligible before `before` are read in `(gc_after, _id)` order from the partial index
    /// `adam_blob_candidate` and paged by that key, so a page that is entirely referenced still
    /// moves the cursor: a digest a surviving run names is kept, however old it is, and a shared
    /// digest is deleted only with the last run that references it.
    ///
    /// **Races** (there is no transaction). A sweep is three steps: [`sweep_read`] a page of
    /// candidates with the token of each, [`sweep_check`] which digests any run names, and
    /// [`sweep_delete`] the unreferenced ones with a **conditional** delete `{_id, gc: <the token
    /// it read>}`, evaluated by the server on the one document. Every writer that changes what a
    /// sweep concluded changes the token: a commit inserts its references, re-tokens the blobs
    /// that are candidates and then checks that the blobs it named are still stored
    /// (`commit_run`); a purge or a cleanup re-tokens the blobs it released; a `put_blob` of a
    /// stored blob re-tokens it and moves its eligibility time. A blob whose token moved since the
    /// page was read is left for the next sweep, and so is the clearing of a referenced blob
    /// (`$unset` is conditional the same way), so a reference removed after the sweep saw it
    /// cannot leave an unreferenced blob unmarked.
    ///
    /// The sweep is read token, check references, fenced delete; the commit is insert references,
    /// re-token, check stored. If the delete comes before the re-token the commit's check finds the
    /// blob gone and the commit fails (its references and rows undone, no run written); if it comes
    /// after, the token no longer matches and the delete removes nothing. So a referenced blob is
    /// never lost, and the only cost of the race is a retried commit.
    pub(super) async fn sweep_blobs(&self, before: Timestamp) -> StoreResult<u64> {
        let mut total = 0;
        let mut after = None;
        loop {
            let page = self.sweep_read(before, after.as_ref()).await?;
            if page.entries.is_empty() {
                return Ok(total);
            }
            let referenced = self.sweep_check(&page).await?;
            total += self.sweep_delete(&page, &referenced).await?;
            if page.last {
                return Ok(total);
            }
            after = page.next;
        }
    }

    /// Step 1 of the sweep: a page of the candidates eligible before `before`, in `(gc_after,
    /// _id)` order from the cursor `after`, each with the token it carries now.
    pub(super) async fn sweep_read(
        &self,
        before: Timestamp,
        after: Option<&(bson::DateTime, String)>,
    ) -> StoreResult<SweepPage> {
        let mut filter = doc! { BLOB_MARK: { "$exists": true } };
        match after {
            None => {
                filter.insert(BLOB_AFTER, doc! { "$lt": date(before) });
            }
            Some((at, id)) => {
                filter.insert(
                    "$or",
                    vec![
                        doc! { BLOB_AFTER: { "$gt": *at, "$lt": date(before) } },
                        doc! { BLOB_AFTER: *at, "_id": { "$gt": id } },
                    ],
                );
            }
        }
        let docs = self
            .blobs
            .find(filter)
            .projection(doc! { "_id": 1, BLOB_AFTER: 1, BLOB_MARK: 1 })
            .sort(doc! { BLOB_AFTER: 1, "_id": 1 })
            .hint(mongodb::options::Hint::Name(
                BLOB_CANDIDATE_INDEX.to_string(),
            ))
            .limit(PURGE_BATCH)
            // One round trip for the page: the default first batch is 101 documents.
            .batch_size(PURGE_BATCH as u32)
            .await
            .map_err(classify)?
            .try_collect::<Vec<Document>>()
            .await
            .map_err(classify)?;
        let mut page = SweepPage {
            entries: Vec::new(),
            next: None,
            last: (docs.len() as i64) < PURGE_BATCH,
        };
        if let Some(last) = docs.last() {
            page.next = Some((
                *last.get_datetime(BLOB_AFTER).map_err(|_| {
                    StoreError::Corrupt("a candidate blob has no `gc_after`".into())
                })?,
                last.get_str("_id")
                    .map_err(|_| StoreError::Corrupt("a blob has no string `_id`".into()))?
                    .to_owned(),
            ));
        }
        page.entries = docs
            .iter()
            .filter_map(|doc| {
                Some((
                    doc.get_str("_id").ok()?.to_owned(),
                    doc.get_str(BLOB_MARK).ok()?.to_owned(),
                ))
            })
            .collect();
        Ok(page)
    }

    /// Step 2: which of the page's digests does any run still name? `distinct` over the
    /// `adam_run_blob_digest` index answers with one value per digest. A `find` returned one row
    /// per *reference* instead (a digest shared by many runs is many rows), so a sweep read, and
    /// the client decoded, every reference in the database.
    pub(super) async fn sweep_check(&self, page: &SweepPage) -> StoreResult<HashSet<String>> {
        let ids: Vec<&str> = page.entries.iter().map(|(id, _)| id.as_str()).collect();
        Ok(self
            .ref_digests(doc! { "digest": { "$in": &ids } })
            .await?
            .into_iter()
            .collect())
    }

    /// Step 3: delete the page's unreferenced blobs, each only if its token is still the one read
    /// in step 1, and clear the marker of the referenced ones the same way. Returns how many went.
    pub(super) async fn sweep_delete(
        &self,
        page: &SweepPage,
        referenced: &HashSet<String>,
    ) -> StoreResult<u64> {
        let fenced = |wanted: bool| -> Vec<Document> {
            page.entries
                .iter()
                .filter(|(id, _)| referenced.contains(id) == wanted)
                .map(|(id, token)| doc! { "_id": id, BLOB_MARK: token })
                .collect()
        };
        let mut total = 0;
        let doomed = fenced(false);
        if !doomed.is_empty() {
            let deleted = self
                .blobs
                .delete_many(doc! { "$or": doomed })
                .await
                .map_err(classify)?;
            total += deleted.deleted_count;
        }
        // A candidate a run names is no candidate: clear it, unless it was re-tokened since the
        // page was read (a reference may have gone in between).
        let named = fenced(true);
        if !named.is_empty() {
            self.blobs
                .update_many(doc! { "$or": named }, doc! { "$unset": { BLOB_MARK: "" } })
                .await
                .map_err(classify)?;
        }
        Ok(total)
    }
}

/// One page of the sweep: the candidates read (`_id`, token), the cursor to read the next page
/// from, and whether this was the last page.
pub(super) struct SweepPage {
    pub(super) entries: Vec<(String, String)>,
    pub(super) next: Option<(bson::DateTime, String)>,
    pub(super) last: bool,
}
