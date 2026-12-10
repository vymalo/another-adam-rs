//! Connecting, naming the collections, migrating and the indexes.

use super::*;

impl MongoStore {
    /// Connect to `uri` and use database `db`. Call [`Store::migrate`] before first use.
    pub async fn connect(uri: &str, db: &str) -> StoreResult<Self> {
        let client = Client::with_uri_str(uri).await.map_err(classify)?;
        Ok(Self::new(client.database(db)))
    }

    /// Use an existing database handle, e.g. the one your app already has.
    pub fn new(db: Database) -> Self {
        Self::build(db, "adam_".to_owned())
    }

    /// Use a different collection-name prefix (default `adam_`).
    pub fn with_collection_prefix(self, prefix: &str) -> StoreResult<Self> {
        let valid = !prefix.is_empty()
            && prefix.len() <= 40
            && prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Err(StoreError::InvalidInput(format!(
                "invalid collection prefix {prefix:?}"
            )));
        }
        Ok(Self::build(self.db, prefix.to_owned()))
    }

    pub fn database(&self) -> &Database {
        &self.db
    }

    pub(super) fn build(db: Database, prefix: String) -> Self {
        // Every read must see this store's own preceding writes (claim
        // read-back, journal winner lookup), so pin reads to the primary even
        // if the connection string prefers secondaries.
        //
        // Every write is acknowledged **from the journal** (`j: true`): the contract is that an
        // acknowledged write survives a crash, and a standalone `mongod` on its default (`w: 1`, no
        // `j`) acknowledges before the journal is flushed, so a SIGKILL loses it. The write concern
        // of the database handle (the URI's `w`, `wtimeoutMS`, `journal`) is kept as it is; only
        // `j` is raised to true, so what the URI asks is never weakened.
        let primary = CollectionOptions::builder()
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .write_concern(journaled(db.write_concern()))
            .build();
        let runs = db.collection_with_options(&format!("{prefix}runs"), primary.clone());
        let journal = db.collection_with_options(&format!("{prefix}journal"), primary.clone());
        let push = db.collection_with_options(&format!("{prefix}push"), primary.clone());
        let blobs = db.collection_with_options(&format!("{prefix}blob"), primary.clone());
        let run_blobs = db.collection_with_options(&format!("{prefix}run_blob"), primary.clone());
        let body = db.collection_with_options(&format!("{prefix}body"), primary.clone());
        let meta = db.collection_with_options(&format!("{prefix}meta"), primary);
        Self {
            db,
            runs,
            journal,
            push,
            blobs,
            run_blobs,
            body,
            meta,
            #[cfg(test)]
            before_cas: std::sync::Arc::new(adam_cell::Cell::new(None)),
            #[cfg(test)]
            before_body_insert: std::sync::Arc::new(adam_cell::Cell::new(None)),
            #[cfg(test)]
            before_pin: std::sync::Arc::new(adam_cell::Cell::new(None)),
        }
    }

    /// Install the test-only hook that runs after a commit's rows and refs and before its CAS.
    #[cfg(test)]
    pub(super) fn set_before_cas(&self, hook: BeforeCas) {
        self.before_cas.set(Some(hook));
    }

    /// Install the test-only hook that runs between a commit's reference insert and its re-token.
    #[cfg(test)]
    pub(super) fn set_before_pin(&self, hook: BeforeCas) {
        self.before_pin.set(Some(hook));
    }

    /// Install the test-only hook that runs after the commit context is read and before the body
    /// rows are inserted.
    #[cfg(test)]
    pub(super) fn set_before_body_insert(&self, hook: BeforeCas) {
        self.before_body_insert.set(Some(hook));
    }

    /// Whether the run exists and is not being purged.
    pub(super) async fn run_exists(&self, id: RunId) -> StoreResult<bool> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id), "purging": { "$ne": true } })
            .projection(doc! { "_id": 1 })
            .await
            .map_err(classify)?;
        Ok(found.is_some())
    }

    /// `_id`s of the runs matching `filter`.
    pub(super) async fn ids(&self, filter: Document, limit: Option<i64>) -> StoreResult<Vec<Bson>> {
        let mut find = self.runs.find(filter).projection(doc! { "_id": 1 });
        if let Some(limit) = limit {
            find = find.limit(limit);
        }
        let docs: Vec<Document> = find
            .await
            .map_err(classify)?
            .try_collect()
            .await
            .map_err(classify)?;
        Ok(docs
            .into_iter()
            .filter_map(|d| d.get("_id").cloned())
            .collect())
    }

    /// The fields `commit_run` reads from the current document before its CAS: no `state`, which
    /// the CAS does not need and a commit must not transfer.
    pub(super) async fn commit_context(&self, id: RunId) -> StoreResult<Option<CommitContext>> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id), "purging": { "$ne": true } })
            .projection(doc! {
                "agent": 1, "conversation_id": 1, "parent_id": 1, "version": 1, "created_at": 1,
                // The head's `body` is all a commit resolves; its agent and artifacts are not
                // transferred on every commit.
                "head.body": 1, "head_version": 1, "last_write_key": 1
            })
            .await
            .map_err(classify)?;
        found.as_ref().map(commit_context_from_doc).transpose()
    }

    /// The version to report when a live attempt of another writer holds a body slot this attempt
    /// needs. That attempt has usually not moved the version yet (it inserted its rows and is about
    /// to compare-and-set), and a `Conflict` that says "expected 3, found 3" names no writer that
    /// moved anything. The version is read again, a bounded number of round trips, until it has
    /// moved; if it never does (the other attempt died: its rows wait for the orphan grace) the
    /// answer is the version it is, which is all there is to say.
    pub(super) async fn version_after_a_live_conflict(
        &self,
        id: RunId,
        expected: u64,
    ) -> StoreResult<Option<u64>> {
        let mut seen = self.live_version(id).await?;
        for _ in 0..LIVE_CONFLICT_READS {
            if seen != Some(expected) {
                break;
            }
            seen = self.live_version(id).await?;
        }
        Ok(seen)
    }

    /// The version of a live run, or `None` if it is gone (or tombstoned by a purge): what a failed
    /// CAS reports, without reading the document.
    pub(super) async fn live_version(&self, id: RunId) -> StoreResult<Option<u64>> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id), "purging": { "$ne": true } })
            .projection(doc! { "version": 1 })
            .await
            .map_err(classify)?;
        found.as_ref().map(|d| get_u64(d, "version")).transpose()
    }

    pub(super) async fn find_journal(
        &self,
        run: RunId,
        seq: u64,
    ) -> StoreResult<Option<JournalEntry>> {
        let found = self
            .journal
            .find_one(doc! { "_id": journal_id(run, seq) })
            .await
            .map_err(classify)?;
        found.as_ref().map(entry_from_doc).transpose()
    }

    /// Append the blob references of one commit attempt of `run`, and return the `(_id, digest)` of
    /// each document written.
    ///
    /// **One document per attempt and digest** (ADR 0095, T2): the `_id` carries the attempt's own
    /// token, so a commit that loses removes exactly the documents it wrote and never the one a
    /// racing commit of the same digest relies on. With one document per `(run, digest)` two
    /// attempts naming the same digest meet at one `_id`: one inserts it, the other skips it as
    /// present, and if the inserter loses and cleans up, the winner's reference is gone. Readers ask
    /// "does a document with this `digest` exist" and "which documents has this `run_id`", so a
    /// digest named twice by one run is two documents and the same answers. A commit that is
    /// retried after a lost acknowledgement is answered by the replay and writes none.
    pub(super) async fn insert_run_blobs(
        &self,
        run: RunId,
        digests: &[BlobId],
        attempt: Uuid,
    ) -> StoreResult<Vec<(String, BlobId)>> {
        let mut seen = HashSet::new();
        let fresh: Vec<(String, BlobId)> = digests
            .iter()
            .filter(|digest| seen.insert(digest.as_str()))
            .map(|digest| (run_blob_id(run, digest, attempt), digest.clone()))
            .collect();
        let docs: Vec<Document> = fresh
            .iter()
            .map(|(id, digest)| {
                doc! {
                    "_id": id.as_str(),
                    "run_id": uuid(run),
                    "digest": digest.as_str(),
                }
            })
            .collect();
        self.run_blobs
            .insert_many(docs)
            .ordered(false)
            .await
            .map_err(classify)?;
        #[cfg(test)]
        {
            let hook = self.before_pin.with(|state| state.take());
            if let Some(BeforeCas(hook)) = hook {
                hook().await;
            }
        }
        // A sweep that read one of these blobs as a candidate and found no reference before the
        // insert above must not delete it: changing the token (after the insert, in a separate
        // statement) makes that sweep's conditional delete match nothing. Blobs that are not
        // candidates need no pin: no sweep reads them.
        self.mark_blobs(fresh.iter().map(|(_, digest)| digest.as_str()), true)
            .await?;
        Ok(fresh)
    }

    /// Give each of `digests` a new candidate token. With `only_candidates` a blob that is not a
    /// candidate is left alone (a commit's pin: nothing reads it); without it the blob becomes a
    /// candidate (a reference is going away, or just went: the sweep must look at it again).
    ///
    /// A new token on every call is what fences the sweep: it deletes or clears a blob only if the
    /// token is still the one it read (`sweep_blobs`).
    pub(super) async fn mark_blobs<'a>(
        &self,
        digests: impl IntoIterator<Item = &'a str>,
        only_candidates: bool,
    ) -> StoreResult<()> {
        let digests: Vec<&str> = digests.into_iter().collect();
        for chunk in digests.chunks(MARK_CHUNK) {
            let mut filter = doc! { "_id": { "$in": chunk } };
            if only_candidates {
                filter.insert(BLOB_MARK, doc! { "$exists": true });
            }
            self.blobs
                .update_many(filter, doc! { "$set": { BLOB_MARK: mark_token() } })
                .await
                .map_err(classify)?;
        }
        Ok(())
    }

    /// Which of `digests` are stored, as hex strings.
    pub(super) async fn stored_among(&self, digests: &[BlobId]) -> StoreResult<HashSet<String>> {
        self.stored_among_names(digests.iter().map(BlobId::as_str))
            .await
    }

    pub(super) async fn stored_among_names<'a>(
        &self,
        digests: impl IntoIterator<Item = &'a str>,
    ) -> StoreResult<HashSet<String>> {
        let digests: Vec<&str> = digests.into_iter().collect();
        let mut found = HashSet::new();
        for chunk in digests.chunks(MARK_CHUNK) {
            let docs = self
                .blobs
                .find(doc! { "_id": { "$in": chunk } })
                .projection(doc! { "_id": 1 })
                .await
                .map_err(classify)?
                .try_collect::<Vec<Document>>()
                .await
                .map_err(classify)?;
            found.extend(
                docs.iter()
                    .filter_map(|doc| doc.get_str("_id").ok().map(str::to_owned)),
            );
        }
        Ok(found)
    }

    /// Delete the references matching `filter` (each one a document of `run_blobs`), and mark the
    /// blobs they named as sweep candidates. `digests` are the digests of the references that go
    /// (read by the caller before the delete).
    ///
    /// The mark is written **before and after** the delete. After: the digest may now be
    /// unreferenced, and a sweep that cleared it while the references stood must see it again.
    /// Before: a crash between the delete and the second mark would leave an unreferenced blob
    /// unmarked for ever, and the references that could name it again are gone; with the first mark
    /// the blob stays a candidate unless a sweep cleared it in that one gap.
    pub(super) async fn drop_refs(&self, filter: Document, digests: &[String]) -> StoreResult<()> {
        self.mark_blobs(digests.iter().map(String::as_str), false)
            .await?;
        self.run_blobs.delete_many(filter).await.map_err(classify)?;
        self.mark_blobs(digests.iter().map(String::as_str), false)
            .await
    }

    /// The distinct digests of the references matching `filter`.
    pub(super) async fn ref_digests(&self, filter: Document) -> StoreResult<Vec<String>> {
        Ok(self
            .run_blobs
            .distinct("digest", filter)
            .await
            .map_err(classify)?
            .into_iter()
            .filter_map(|digest| match digest {
                Bson::String(digest) => Some(digest),
                _ => None,
            })
            .collect())
    }
}

/// Create the indexes that don't exist yet. Re-issuing `createIndexes` for
/// existing indexes is a no-op on MongoDB, but skipping them saves a round of
/// catalog work on every boot and sidesteps servers that handle it poorly.
///
/// **The match is by name only.** Changing an index's keys without changing its name leaves an
/// existing database on the old keys for ever, silently: `adam_list_status`'s order is a contract
/// now, and a future change to it needs a new name (the PostgreSQL adapter needed an explicit
/// `DROP INDEX` for exactly this reason when version 4 replaced `runs_list`).
pub(super) async fn ensure_indexes<const N: usize>(
    coll: &Collection<Document>,
    models: [IndexModel; N],
) -> StoreResult<()> {
    const NAMESPACE_NOT_FOUND: i32 = 26;
    let existing = match coll.list_index_names().await {
        Ok(names) => names,
        Err(err) if matches!(err.kind.as_ref(), ErrorKind::Command(c) if c.code == NAMESPACE_NOT_FOUND) => {
            Vec::new()
        }
        Err(err) => return Err(classify(err)),
    };
    let missing: Vec<IndexModel> = models
        .into_iter()
        .filter(|m| {
            let name = m.options.as_ref().and_then(|o| o.name.as_deref());
            !name.is_some_and(|n| existing.iter().any(|e| e == n))
        })
        .collect();
    if !missing.is_empty() {
        coll.create_indexes(missing).await.map_err(classify)?;
    }
    Ok(())
}
