//! MongoDB implementation of [`adam_core::Store`].
//!
//! # Collections
//!
//! Five collections (names prefixed, `adam_` by default):
//!
//! * `adam_runs`: one document per run. `_id` is the run's UUID (BSON binary
//!   subtype 4), `state` is a real BSON document (see [`codec`] for how keys
//!   like `$ref` are escaped), so runs are queryable from `mongosh`.
//! * `adam_journal`: one document per recorded step, `_id` = `"<run>:<seq>"`, with `signature` a
//!   string or `null` (the runtime's `adam-step/v1` signature, ADR 0068).
//! * `adam_push` (schema version 3): one document per A2A push-notification configuration,
//!   `_id` = `"<run>:<config id>"` (a run id is 36 characters, so the join is unambiguous).
//!   `config` holds the webhook **with its credentials, as the client gave them**; `cursor` is how
//!   far delivery got. Deleted with its run by the purge.
//! * `adam_blob` (schema version 5, part 1): file bytes out of the run. `_id` is the digest (64
//!   lower-case hex), `bytes` the content, `size` its length, `created_at` when it was first
//!   written. Global and content-addressed: every run that names a digest shares it. `gc`
//!   (schema version 6) is the **sweep candidate marker**: a token that is present while the blob
//!   may be unreferenced and absent once a sweep has seen a run name it (see `sweep_blobs`).  `gc_after` is when it becomes eligible for a sweep (first write or last `put_blob`).
//! * `adam_run_blob` (schema version 5, part 1): the append-only set of digests one run
//!   references, `_id` = `"<run>:<digest>"`, deleted with its run by the purge.
//! * `adam_body` (schema version 5, part 2): one document per transcript row, `_id` =
//!   `"<run>:<generation>:<idx>"`, `message` the row as BSON, `written_at` when the row was
//!   written. A commit names its generation in the head it writes; rows no head names are ignored
//!   and collected an hour after the generation was superseded. Deleted with its run by the purge.
//!
//! A run document written before schema version 5, part 2 has neither a `head` nor a
//! `head_version` field. `{head_version: null}` matches a missing field, as `owner` did for
//! version 2, so no document is rewritten by the migration.
//!
//! # Concurrency without transactions
//!
//! Every operation is a single-document atomic write, so this store works on a
//! **standalone `mongod`** as well as replica sets and Atlas; no multi-document
//! transactions are used.
//!
//! * Commits: `findOneAndUpdate({_id, version: expected}, {$inc: {version: 1}, ..})`, after a
//!   read projected to the metadata (no `state`) for `agent`/`conversation_id` and the record.
//!   A commit's blob references and transcript rows are inserted **before** the CAS; a commit that
//!   loses deletes the rows its `writer` added (never one the winner's head names). The body insert
//!   is checked for completeness first — a row that did not land aborts the commit before the CAS,
//!   so a head never names a partial set. A duplicate slot is resolved by content and age: an
//!   identical foreign row is adopted, a differing one older than the orphan grace is collected and
//!   the insert retried once, and a live attempt's differing row is a `Conflict`.
//! * Journal: one upsert on the deterministic `_id = "<run>:<seq>"`, `findOneAndUpdate` with an
//!   update pipeline that fills the fields only when the entry is not stored, asked for the
//!   document as it was before. `null` means this call wrote it: one check follows that the run
//!   still lives and is not being purged (a purge tombstones the run before it deletes the journal,
//!   so the check after the write is safe), and the entry goes back out when it does not. A
//!   document means an earlier writer won: it is compared and returned, one round trip.
//! * Blobs: `insertOne` on `_id = <digest>`; a duplicate key is a no-op, because the bytes behind
//!   a digest never change. The references are one unordered `insertMany`, duplicates ignored.
//! * Claiming: one `findOneAndUpdate` per run leased (filter: due, no live lease, not busy; sort:
//!   `sched_at`, `_id`), which returns the document it leased and ends at the first `null`.
//!   MongoDB re-evaluates the filter under the document's lock, so two workers can't both lease a
//!   run, with no candidate read, no read-back and no retry.
//! * Owner: a pinned claim (`ClaimScope::Pinned`) adds `owner: null or worker` to the same
//!   filter and `$set`s `owner` in the same update. `{ owner: null }` matches a missing
//!   field, so runs written before schema version 2 need no migration. Releasing a lease
//!   leaves `owner` alone.
//! * Push configurations: claiming is a loop of `findOneAndUpdate` (filter: active, due, no live
//!   lease; sort: `next_attempt_at`), each one atomic on its document; progress is
//!   `findOneAndUpdate({_id, version: expected}, ..)`; putting an id is one upsert (`$inc` of
//!   `version`, so 1 when new) and a check that the run lives.
//! * Activity: one aggregation (`$match`, `$group`).
//! * One open run per conversation: every run has an `open_key` with a plain
//!   unique index. Open runs with a conversation use
//!   `open_conversation_key(agent, conversation)`; every other run uses
//!   `"~<run id>"`, which is unique by construction. This avoids partial or
//!   sparse indexes, which not every MongoDB-compatible server supports.

pub mod codec;
#[cfg(feature = "memory")]
pub mod evidence;
#[cfg(feature = "memory")]
pub mod memory;

use std::collections::HashSet;
use std::time::Duration;

use adam_core::store::{
    add_ttl, head_body, now, open_conversation_key, sched_at, set_head_body, storable,
    storable_owned, truncate_ms,
};
use adam_core::time::Timestamp;
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, ConversationScope, JournalEntry, Lease, NewPushConfig,
    NewRun, PushProgress, PushRecord, PushState, RunHeader, RunId, RunQuery, RunRecord, RunStatus,
    RunUpdate, Store, StoreActivity, StoreError, StoreResult,
};
use adam_error::ErrorClass;
use async_trait::async_trait;
use futures::TryStreamExt;
use jiff::SignedDuration;
use mongodb::bson::{self, Bson, Document, doc};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::options::{
    CollectionOptions, IndexOptions, ReadPreference, ReturnDocument, SelectionCriteria,
    UpdateModifications, WriteConcern,
};
use mongodb::{Client, Collection, Database, IndexModel};
use serde_json::Value;
use uuid::Uuid;

use codec::{bson_to_json, json_to_bson};

/// Current schema version written to the `<prefix>meta` collection.
///
/// * 1: the first schema.
/// * 2: `owner` on runs (see [`ClaimScope`]). A missing field reads as no owner, so nothing
///   is rewritten; the number only says which release last migrated.
/// * 3: the `push` collection (A2A push-notification configurations and their delivery progress)
///   and the index `ListTasks` reads runs by (`adam_list`).
/// * 4: `adam_list_status`, the same listing with `status` before the sort keys, so a status
///   filter is answered from the index. `migrate()` creates a missing index on every run, so a
///   version 3 database gets it without a rewrite.
/// * 5, part 1: file bytes out of the run. `adam_blob` (content-addressed) and `adam_run_blob`
///   (the digests a run references). Nothing is rewritten: a version 4 document has no blob field
///   at all.
/// * 5, part 2: the shadow. `head` and `head_version` on a run document, and `adam_body` (one
///   document per transcript row). Nothing is rewritten either: a version 4 document has neither
///   field, and a commit that writes no head leaves the stored one alone.
/// * 6: the sweep candidate marker `gc` on a blob (`adam_blob_candidate`, a partial index on it).
///   `migrate()` marks every blob an earlier version stored, once, so the first sweep examines
///   them all and clears the referenced ones; from then on a sweep reads the candidates only.
pub const SCHEMA_VERSION: i32 = 6;

const DUPLICATE_KEY: i32 = 11000;
const OPEN_CONVERSATION_INDEX: &str = "adam_open_conversation";
/// Purge deletes in batches of this many runs.
const PURGE_BATCH: i64 = 500;

/// The field of a blob document that marks it a sweep candidate (schema version 6), and the
/// partial index over the marked blobs.
const BLOB_MARK: &str = "gc";
/// When a candidate becomes eligible for the sweep: the time the blob was first written, or last
/// put again. The sweep's cutoff reads this, so a blob that was just put is never taken, whatever
/// `created_at` (first written) says.
const BLOB_AFTER: &str = "gc_after";
const BLOB_CANDIDATE_INDEX: &str = "adam_blob_candidate";

/// The write concern of every collection: the database handle's (the URI's `w`, `wtimeoutMS`, `journal`), with `j: true`
/// added, never removed.
fn journaled(inherited: Option<&WriteConcern>) -> WriteConcern {
    let mut concern = inherited.cloned().unwrap_or_default();
    concern.journal = Some(true);
    concern
}

/// A test-only hook that runs after a commit's rows and refs are written and before its CAS, so a
/// test can force a real lost race (another commit lands in the gap).
#[cfg(test)]
#[derive(Clone)]
struct BeforeCas(
    std::sync::Arc<
        dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
    >,
);

#[cfg(test)]
impl std::fmt::Debug for BeforeCas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BeforeCas")
    }
}

/// A [`Store`] backed by MongoDB (5.0+, standalone or replica set).
#[derive(Clone, Debug)]
pub struct MongoStore {
    db: Database,
    runs: Collection<Document>,
    journal: Collection<Document>,
    push: Collection<Document>,
    blobs: Collection<Document>,
    run_blobs: Collection<Document>,
    body: Collection<Document>,
    meta: Collection<Document>,
    /// A test-only hook, shared by clones, run after the rows/refs and before the CAS.
    #[cfg(test)]
    before_cas: std::sync::Arc<adam_cell::Cell<Option<BeforeCas>>>,
    /// A test-only hook, shared by clones, run after the commit context is read and before the
    /// body rows are inserted: a test can let a winner commit in that gap.
    #[cfg(test)]
    before_body_insert: std::sync::Arc<adam_cell::Cell<Option<BeforeCas>>>,
    /// A test-only hook, shared by clones, run after a commit inserted its blob references and
    /// before it re-tokens the blobs: a test can let a sweep delete in that gap.
    #[cfg(test)]
    before_pin: std::sync::Arc<adam_cell::Cell<Option<BeforeCas>>>,
}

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

    fn build(db: Database, prefix: String) -> Self {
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
    fn set_before_cas(&self, hook: BeforeCas) {
        self.before_cas.set(Some(hook));
    }

    /// Install the test-only hook that runs between a commit's reference insert and its re-token.
    #[cfg(test)]
    fn set_before_pin(&self, hook: BeforeCas) {
        self.before_pin.set(Some(hook));
    }

    /// Install the test-only hook that runs after the commit context is read and before the body
    /// rows are inserted.
    #[cfg(test)]
    fn set_before_body_insert(&self, hook: BeforeCas) {
        self.before_body_insert.set(Some(hook));
    }

    /// Whether the run exists and is not being purged.
    async fn run_exists(&self, id: RunId) -> StoreResult<bool> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id), "purging": { "$ne": true } })
            .projection(doc! { "_id": 1 })
            .await
            .map_err(classify)?;
        Ok(found.is_some())
    }

    /// `_id`s of the runs matching `filter`.
    async fn ids(&self, filter: Document, limit: Option<i64>) -> StoreResult<Vec<Bson>> {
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
    async fn commit_context(&self, id: RunId) -> StoreResult<Option<CommitContext>> {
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
    async fn version_after_a_live_conflict(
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
    async fn live_version(&self, id: RunId) -> StoreResult<Option<u64>> {
        let found = self
            .runs
            .find_one(doc! { "_id": uuid(id), "purging": { "$ne": true } })
            .projection(doc! { "version": 1 })
            .await
            .map_err(classify)?;
        found.as_ref().map(|d| get_u64(d, "version")).transpose()
    }

    async fn find_journal(&self, run: RunId, seq: u64) -> StoreResult<Option<JournalEntry>> {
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
    async fn insert_run_blobs(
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
    async fn mark_blobs<'a>(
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
    async fn stored_among(&self, digests: &[BlobId]) -> StoreResult<HashSet<String>> {
        self.stored_among_names(digests.iter().map(BlobId::as_str))
            .await
    }

    async fn stored_among_names<'a>(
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
    async fn drop_refs(&self, filter: Document, digests: &[String]) -> StoreResult<()> {
        self.mark_blobs(digests.iter().map(String::as_str), false)
            .await?;
        self.run_blobs.delete_many(filter).await.map_err(classify)?;
        self.mark_blobs(digests.iter().map(String::as_str), false)
            .await
    }

    /// The distinct digests of the references matching `filter`.
    async fn ref_digests(&self, filter: Document) -> StoreResult<Vec<String>> {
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

/// How many digests one marking statement names.
const MARK_CHUNK: usize = 1000;

/// How many times `put_blob` retries when a sweep removes the blob it found stored.
const PUT_ATTEMPTS: usize = 5;

/// A fresh candidate token. Unique per marking, so a sweep that read a blob before a later marking
/// can tell it changed.
fn mark_token() -> String {
    Uuid::new_v4().to_string()
}

// ---------------------------------------------------------------------------
// Encoding helpers

fn uuid(id: RunId) -> Bson {
    Bson::from(bson::Uuid::from_bytes(id.0.into_bytes()))
}

fn date(t: Timestamp) -> Bson {
    // `truncate_ms` floors as chrono's `timestamp_millis` did; jiff's `as_millisecond` would
    // truncate toward zero for a pre-1970 cutoff, one millisecond off the old bytes.
    Bson::DateTime(bson::DateTime::from_millis(truncate_ms(t).as_millisecond()))
}

fn opt_date(t: Option<Timestamp>) -> Bson {
    t.map(date).unwrap_or(Bson::Null)
}

/// How many times a refused attempt re-reads the version while a live attempt of another writer has
/// not moved it yet (see `version_after_a_live_conflict`).
const LIVE_CONFLICT_READS: usize = 200;

fn journal_id(run: RunId, seq: u64) -> String {
    format!("{run}:{seq}")
}

/// The `_id` of one commit attempt's reference to a digest. A run id is 36 characters and a digest
/// 64, so the join is unambiguous; the attempt token (a fresh UUID per commit call) keeps two racing
/// attempts apart, so each removes only its own document. Documents written before this form are
/// `<run>:<digest>`; readers never parse the `_id`.
fn run_blob_id(run: RunId, digest: &BlobId, attempt: Uuid) -> String {
    format!("{run}:{digest}:{attempt}")
}

/// A body generation id as BSON.
fn generation_uuid(generation: Uuid) -> Bson {
    Bson::from(bson::Uuid::from_bytes(generation.into_bytes()))
}

/// The `_id` of one body row: `(run, generation, idx)`, the generation's identity and the row's
/// position.
fn body_id(run: RunId, generation: Uuid, idx: u32) -> String {
    format!("{run}:{generation}:{idx}")
}

/// How long a superseded body generation stays readable before the next commit of its run collects
/// it.
const BODY_GC_GRACE: SignedDuration = SignedDuration::from_hours(1);

/// How old a foreign attempt's body row must be before a commit may collect it.
///
/// A row is written just before its attempt's CAS, so the age that separates a live attempt from a
/// dead one is the **insert→CAS gap** (milliseconds): 5 minutes is far longer than that gap, and
/// longer than the runtime's default 30 s lease. A row older than it belongs to an attempt that
/// died between its insert and its CAS; nothing else will collect it, because the head it never
/// wrote does not name it and the run may not be terminal.
const BODY_ORPHAN_GRACE: SignedDuration = SignedDuration::from_mins(5);

/// One row as the document `adam_body` holds.
fn body_doc(
    run: RunId,
    generation: Uuid,
    writer: Uuid,
    row: &BodyRow,
    written_at: Timestamp,
) -> StoreResult<Document> {
    let idx = i32::try_from(row.idx).map_err(|_| {
        StoreError::InvalidInput(format!("body index {} exceeds i32::MAX", row.idx))
    })?;
    Ok(doc! {
        "_id": body_id(run, generation, row.idx),
        "run_id": uuid(run),
        "generation": generation_uuid(generation),
        "writer": generation_uuid(writer),
        "idx": idx,
        "message": json_to_bson(&storable(&row.message))?,
        "written_at": date(written_at),
    })
}

/// Whether a body insert landed every row: `inserted + duplicate_keys == expected`.
///
/// A duplicate key is a row that is already there (a retry of the same attempt); any other failure
/// means a row is missing, and the commit must abort **before** the CAS so a head never names a
/// generation that is missing a row.
fn body_insert_is_complete(inserted: usize, duplicates: usize, expected: usize) -> bool {
    inserted + duplicates == expected
}

/// The `(inserted, duplicates)` of an unordered `insert_many` that failed, from the write errors it
/// reports. `None` when the error is not an `InsertMany` answer, or when the server reported a
/// **write concern** error: the write may or may not have landed, so nothing can be said about what
/// is complete, and the commit must abort before the CAS.
fn body_insert_counts(err: &mongodb::error::Error, expected: usize) -> Option<(usize, usize)> {
    let ErrorKind::InsertMany(failure) = err.kind.as_ref() else {
        return None;
    };
    if failure.write_concern_error.is_some() {
        return None;
    }
    let errors = failure.write_errors.as_ref()?;
    let duplicates = errors
        .iter()
        .filter(|write| write.code == DUPLICATE_KEY)
        .count();
    Some((expected.saturating_sub(errors.len()), duplicates))
}
/// The transcript rows one commit writes, resolved before the CAS: the generation, where the
/// append starts, this attempt's writer, the full transcript and the write time.
struct BodyPlan {
    generation: Uuid,
    start: usize,
    writer: Uuid,
    rows: Vec<BodyRow>,
    written_at: Timestamp,
}

/// Whether a stored foreign row is the row this attempt would write at the same index: the
/// message after the same [`storable`] normalization [`body_doc`] applied, never the raw bytes.
fn foreign_row_matches(stored: &Document, rows: &[BodyRow]) -> bool {
    let Ok(idx) = get_u64(stored, "idx") else {
        return false;
    };
    let Ok(idx) = usize::try_from(idx) else {
        return false;
    };
    let Some(expected) = rows.get(idx) else {
        return false;
    };
    let expected = storable(&expected.message);
    stored
        .get("message")
        .and_then(|message| bson_to_json(message).ok())
        .is_some_and(|message| message == *expected)
}

/// The digests a v5 head's file artifacts name: what a losing commit must not collect.
fn head_digests(head: &Value) -> HashSet<BlobId> {
    head.get("artifacts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|artifact| {
            artifact
                .get("file")?
                .get("digest")?
                .as_str()
                .and_then(BlobId::from_hex)
        })
        .collect()
}

/// The filters of a [`RunQuery`] (not its position or its limit).
///
/// A run a purge has tombstoned is not filtered out: `purging` has no index, so checking it here
/// would make the listing fetch every candidate document (state included) to test one boolean. The
/// tombstone is short-lived but not instant: the sweep deletes a batch of them after deleting their
/// journals and push configs, and a crash in between leaves them until the next sweep.
/// `commit_run` still refuses to revive one.
fn run_query_filter(query: &RunQuery) -> Document {
    let mut filter = doc! { "agent": &query.agent };
    match &query.scope {
        // An anchored, escaped prefix is a range over the index `(agent, conversation_id, ..)`.
        ConversationScope::Prefix(prefix) => {
            filter.insert(
                "conversation_id",
                doc! { "$regex": format!("^{}", regex_escape(prefix)) },
            );
        }
        ConversationScope::Exact(conversation) => {
            filter.insert("conversation_id", conversation);
        }
    }
    if let Some(statuses) = &query.statuses {
        let statuses: Vec<&str> = statuses.iter().map(|s| s.as_str()).collect();
        filter.insert("status", doc! { "$in": statuses });
    }
    if let Some(since) = query.updated_since {
        filter.insert("updated_at", doc! { "$gte": date(truncate_ms(since)) });
    }
    filter
}

/// `text` as a regular expression that matches exactly that text: every character that is not a
/// letter, a digit or `_` is escaped.
fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

fn push_key(run: RunId, id: &str) -> String {
    format!("{run}:{id}")
}

fn push_from_doc(d: &Document) -> StoreResult<PushRecord> {
    let state = get_str(d, "state")?.ok_or_else(|| bad("state"))?;
    Ok(PushRecord {
        run: get_uuid(d, "run_id")?.ok_or_else(|| bad("run_id"))?,
        id: get_str(d, "id")?.ok_or_else(|| bad("id"))?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        owner: get_str(d, "owner")?.ok_or_else(|| bad("owner"))?,
        config: bson_to_json(d.get("config").ok_or_else(|| bad("config"))?)?,
        cursor: bson_to_json(d.get("cursor").ok_or_else(|| bad("cursor"))?)?,
        state: PushState::parse(&state).ok_or_else(|| bad("state"))?,
        attempts: u32::try_from(get_u64(d, "attempts")?).map_err(|_| bad("attempts"))?,
        last_error: get_str(d, "last_error")?,
        next_attempt_at: get_date(d, "next_attempt_at")?.ok_or_else(|| bad("next_attempt_at"))?,
        version: get_u64(d, "version")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        updated_at: get_date(d, "updated_at")?.ok_or_else(|| bad("updated_at"))?,
    })
}

fn open_key(id: RunId, agent: &str, conversation: Option<&str>, status: RunStatus) -> String {
    match conversation {
        Some(conv) if status.is_open() => open_conversation_key(agent, conv),
        _ => format!("~{id}"),
    }
}

fn to_i64(n: u64, what: &str) -> StoreResult<i64> {
    i64::try_from(n).map_err(|_| StoreError::InvalidInput(format!("{what} {n} exceeds i64::MAX")))
}

fn bad(field: &str) -> StoreError {
    StoreError::Corrupt(format!(
        "missing or malformed field {field:?} in stored document"
    ))
}

fn get_uuid(d: &Document, field: &str) -> StoreResult<Option<RunId>> {
    match d.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Binary(b)) => Uuid::from_slice(&b.bytes)
            .map(|u| Some(RunId(u)))
            .map_err(|_| bad(field)),
        Some(_) => Err(bad(field)),
    }
}

fn get_date(d: &Document, field: &str) -> StoreResult<Option<Timestamp>> {
    match d.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::DateTime(t)) => Timestamp::from_millisecond(t.timestamp_millis())
            .map(Some)
            .map_err(|_| bad(field)),
        Some(_) => Err(bad(field)),
    }
}

fn get_str(d: &Document, field: &str) -> StoreResult<Option<String>> {
    match d.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad(field)),
    }
}

fn get_u64(d: &Document, field: &str) -> StoreResult<u64> {
    let n = match d.get(field) {
        Some(Bson::Int64(n)) => *n,
        Some(Bson::Int32(n)) => i64::from(*n),
        _ => return Err(bad(field)),
    };
    u64::try_from(n).map_err(|_| bad(field))
}

fn run_from_doc(d: &Document) -> StoreResult<RunRecord> {
    let state = bson_to_json(d.get("state").ok_or_else(|| bad("state"))?)?;
    run_from_doc_with_state(d, state)
}

/// The run as a reader sees it in the contract release (ADR 0055): the current head when the
/// document has one (`head_version == version`), the stored `state` otherwise. The head is stored
/// beside the state on the same document, so a read that already has the document pays nothing.
///
/// A **tombstoned** run whose head is behind the version (a pre-S3 process failed a converted run
/// with `state = null`, no head and the version bumped) serves the head: it is the only readable
/// document, and serving it is the one-line repair. A head that is BSON `null` is not a head.
fn served_from_doc(d: &Document) -> StoreResult<RunRecord> {
    let version = get_u64(d, "version")?;
    // A missing or null `head_version` is a run no commit has written a head for; a head written
    // at an older version was superseded by a commit that did not rebuild it, and is stale.
    let current = match d.get("head_version") {
        None | Some(Bson::Null) => false,
        Some(_) => get_u64(d, "head_version")? == version,
    };
    let tombstoned = matches!(d.get("state"), Some(Bson::Null));
    if (current || tombstoned)
        && let Some(head @ Bson::Document(_)) = d.get("head")
    {
        return run_from_doc_with_state(d, bson_to_json(head)?);
    }
    run_from_doc(d)
}

/// [`run_from_doc`] with the `state` already decoded: a projection may carry the head instead of
/// the state, and the record's own fields are the same either way.
fn run_from_doc_with_state(d: &Document, state: Value) -> StoreResult<RunRecord> {
    let status = get_str(d, "status")?.ok_or_else(|| bad("status"))?;
    Ok(RunRecord {
        id: get_uuid(d, "_id")?.ok_or_else(|| bad("_id"))?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        conversation_id: get_str(d, "conversation_id")?,
        parent_id: get_uuid(d, "parent_id")?,
        status: RunStatus::parse(&status).ok_or_else(|| bad("status"))?,
        state,
        wake_at: get_date(d, "wake_at")?,
        version: get_u64(d, "version")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        updated_at: get_date(d, "updated_at")?.ok_or_else(|| bad("updated_at"))?,
    })
}

/// A document of [`MongoStore::run_header`]'s projection: the record's metadata and its lease,
/// never `state`.
fn run_header_from_doc(d: &Document) -> StoreResult<RunHeader> {
    let status = get_str(d, "status")?.ok_or_else(|| bad("status"))?;
    Ok(RunHeader {
        id: get_uuid(d, "_id")?.ok_or_else(|| bad("_id"))?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        conversation_id: get_str(d, "conversation_id")?,
        parent_id: get_uuid(d, "parent_id")?,
        status: RunStatus::parse(&status).ok_or_else(|| bad("status"))?,
        wake_at: get_date(d, "wake_at")?,
        version: get_u64(d, "version")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        updated_at: get_date(d, "updated_at")?.ok_or_else(|| bad("updated_at"))?,
        lease_until: get_date(d, "lease_until")?,
    })
}

/// The fields [`MongoStore::commit_context`] reads: everything `commit_run` needs to build the
/// record it returns and the `open_key`, and nothing else.
struct CommitContext {
    version: u64,
    agent: String,
    conversation_id: Option<String>,
    parent_id: Option<RunId>,
    created_at: Timestamp,
    /// The v5 head, when one was written; a commit that appends reads its `body` generation.
    head: Option<serde_json::Value>,
    /// The version the head was written at; a stale head names no current generation.
    head_version: Option<u64>,
    /// The key of the run's last commit (ADR 0094, K1).
    last_write_key: Option<String>,
}

fn commit_context_from_doc(d: &Document) -> StoreResult<CommitContext> {
    let head = match d.get("head") {
        None | Some(Bson::Null) => None,
        Some(head) => Some(bson_to_json(head)?),
    };
    let head_version = match d.get("head_version") {
        None | Some(Bson::Null) => None,
        Some(_) => Some(get_u64(d, "head_version")?),
    };
    Ok(CommitContext {
        version: get_u64(d, "version")?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        conversation_id: get_str(d, "conversation_id")?,
        parent_id: get_uuid(d, "parent_id")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        head,
        head_version,
        last_write_key: get_str(d, "last_write_key")?,
    })
}

fn entry_from_doc(d: &Document) -> StoreResult<JournalEntry> {
    Ok(JournalEntry {
        seq: get_u64(d, "seq")?,
        name: get_str(d, "name")?.ok_or_else(|| bad("name"))?,
        ok: d.get_bool("ok").map_err(|_| bad("ok"))?,
        payload: bson_to_json(d.get("payload").ok_or_else(|| bad("payload"))?)?,
        recorded_at: get_date(d, "recorded_at")?.ok_or_else(|| bad("recorded_at"))?,
        signature: match d.get("signature") {
            // A document written before the feature carries no member, and the writer stores
            // `null` for an entry without a signature (ADR 0068).
            None | Some(Bson::Null) => None,
            Some(Bson::String(signature)) => Some(signature.clone()),
            Some(_) => return Err(bad("signature")),
        },
    })
}

/// Decide what a driver error means to the caller and box it as the source.
///
/// Network, DNS, pool and server-selection failures, and errors the server labels transient
/// or retryable, may succeed later: `Transient`. A reply that cannot be decoded is `Corrupt`.
/// A refused login is `Unauthenticated`, a rejected argument or TLS setup is `Invalid`, and
/// any other rejected command is `Internal`: repeating it cannot help.
fn classify(err: mongodb::error::Error) -> StoreError {
    let class = if err.contains_label("TransientTransactionError")
        || err.contains_label("RetryableWriteError")
    {
        ErrorClass::Transient
    } else {
        match err.kind.as_ref() {
            ErrorKind::Io(_)
            | ErrorKind::DnsResolve { .. }
            | ErrorKind::ConnectionPoolCleared { .. }
            | ErrorKind::ServerSelection { .. }
            | ErrorKind::Transaction { .. } => ErrorClass::Transient,
            ErrorKind::BsonDeserialization(_) | ErrorKind::InvalidResponse { .. } => {
                ErrorClass::Corrupt
            }
            ErrorKind::Authentication { .. } => ErrorClass::Unauthenticated,
            ErrorKind::InvalidArgument { .. } | ErrorKind::InvalidTlsConfig { .. } => {
                ErrorClass::Invalid
            }
            _ => ErrorClass::Internal,
        }
    };
    StoreError::Backend {
        class,
        source: Box::new(err),
    }
}

pub(crate) fn is_duplicate_key(err: &mongodb::error::Error) -> bool {
    match err.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(e)) => e.code == DUPLICATE_KEY,
        ErrorKind::Command(e) => e.code == DUPLICATE_KEY,
        ErrorKind::InsertMany(e) => e
            .write_errors
            .as_ref()
            .is_some_and(|errs| errs.iter().any(|w| w.code == DUPLICATE_KEY)),
        _ => false,
    }
}

// ---------------------------------------------------------------------------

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
                // A second `$or` needs `$and`. `{ owner: null }` also matches a missing field.
                claimable.insert(
                    "$and",
                    vec![doc! { "$or": [ { "owner": Bson::Null }, { "owner": worker } ] }],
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
        // One aggregation: the runs under a lease, and the earliest `sched_at` of those without a
        // live one. `$min` skips `null`; a missing `lease_until` is read as free.
        let pipeline = vec![
            doc! { "$match": {
                "agent": { "$in": agents },
                "sched_at": { "$ne": Bson::Null },
            } },
            doc! { "$group": {
                "_id": Bson::Null,
                "busy": { "$sum": { "$cond": [ { "$gt": [ "$lease_until", at.clone() ] }, 1, 0 ] } },
                "next": { "$min": { "$cond": [
                    { "$lte": [ { "$ifNull": [ "$lease_until", at.clone() ] }, at ] },
                    "$sched_at",
                    Bson::Null,
                ] } },
            } },
        ];
        let row = self
            .runs
            .aggregate(pipeline)
            .await
            .map_err(classify)?
            .try_next()
            .await
            .map_err(classify)?;
        let (busy, next_due_at) = match row {
            None => (0, None),
            Some(row) => {
                let busy = get_u64(&row, "busy")?;
                (busy, get_date(&row, "next")?)
            }
        };
        Ok(StoreActivity {
            busy,
            next_due_at,
            // ANR-1575 groups the open runs by epoch here; until then the answer says unknown.
            open_runs: None,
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

impl MongoStore {
    /// Take back what a refused commit wrote before its compare-and-set: the rows of its `writer`
    /// and the references it added, never what the current head names. Nothing is written for a
    /// commit that carried no rows and no new reference, so a refusal of that kind costs nothing.
    async fn undo_refused(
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
    async fn delete_loser(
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
    async fn write_body_rows(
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
    async fn sweep_blobs(&self, before: Timestamp) -> StoreResult<u64> {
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
    async fn sweep_read(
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
    async fn sweep_check(&self, page: &SweepPage) -> StoreResult<HashSet<String>> {
        let ids: Vec<&str> = page.entries.iter().map(|(id, _)| id.as_str()).collect();
        Ok(self
            .ref_digests(doc! { "digest": { "$in": &ids } })
            .await?
            .into_iter()
            .collect())
    }

    /// Step 3: delete the page's unreferenced blobs, each only if its token is still the one read
    /// in step 1, and clear the marker of the referenced ones the same way. Returns how many went.
    async fn sweep_delete(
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
struct SweepPage {
    entries: Vec<(String, String)>,
    next: Option<(bson::DateTime, String)>,
    last: bool,
}

/// Create the indexes that don't exist yet. Re-issuing `createIndexes` for
/// existing indexes is a no-op on MongoDB, but skipping them saves a round of
/// catalog work on every boot and sidesteps servers that handle it poorly.
///
/// **The match is by name only.** Changing an index's keys without changing its name leaves an
/// existing database on the old keys for ever, silently: `adam_list_status`'s order is a contract
/// now, and a future change to it needs a new name (the PostgreSQL adapter needed an explicit
/// `DROP INDEX` for exactly this reason when version 4 replaced `runs_list`).
async fn ensure_indexes<const N: usize>(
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

fn check_same_step(
    run: RunId,
    existing: JournalEntry,
    requested: JournalEntry,
) -> StoreResult<JournalEntry> {
    if existing.name != requested.name {
        return Err(StoreError::NonDeterminism {
            run,
            seq: requested.seq,
            recorded: existing.name,
            requested: requested.name,
        });
    }
    Ok(existing)
}

#[cfg(test)]
mod conversion_counter {
    use std::cell::Cell;

    // Thread-local: a write test that asserts no conversion must not see the codec's unit
    // tests, which run in parallel on their own threads.
    thread_local! {
        static CALLS: Cell<usize> = const { Cell::new(0) };
    }

    pub fn bump() {
        CALLS.with(|calls| calls.set(calls.get() + 1));
    }

    pub fn calls() -> usize {
        CALLS.with(Cell::get)
    }
}

#[cfg(test)]
mod classify_tests {
    use super::*;
    use adam_error::Classify;

    fn class_of(kind: impl Into<ErrorKind>) -> ErrorClass {
        classify(mongodb::error::Error::from(kind.into())).class()
    }

    #[test]
    fn driver_errors_are_classified_by_what_they_mean() {
        let io = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        assert_eq!(class_of(io), ErrorClass::Transient);
        let decode = bson::from_document::<u32>(doc! {}).unwrap_err();
        assert_eq!(class_of(decode), ErrorClass::Corrupt);
        assert_eq!(
            class_of(ErrorKind::SessionsNotSupported),
            ErrorClass::Internal
        );
        assert_eq!(
            classify(mongodb::error::Error::custom("x")).class(),
            ErrorClass::Internal
        );
    }

    #[test]
    fn the_driver_error_is_kept_as_the_source() {
        let e = classify(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
        assert!(e.is_retryable());
        assert!(std::error::Error::source(&e).is_some_and(|s| s.is::<mongodb::error::Error>()));
    }
}

#[cfg(test)]
mod round_trip_tests {
    use std::sync::Arc;

    use mongodb::event::EventHandler;
    use mongodb::event::command::CommandEvent;
    use mongodb::options::ClientOptions;
    use serde_json::json;

    use super::*;

    /// A store whose client reports every command it starts, so a test can count the round trips
    /// of one operation. The callback runs on the operation's own task, so nothing races.
    async fn counted() -> Option<(MongoStore, Arc<adam_cell::Cell<Vec<String>>>)> {
        let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
        let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
        let seen = Arc::new(adam_cell::Cell::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let mut options = ClientOptions::parse(&uri).await.expect("options");
        options.command_event_handler = Some(EventHandler::callback(move |event: CommandEvent| {
            if let CommandEvent::Started(event) = event {
                sink.with(|state| state.push(event.command_name));
            }
        }));
        let client = Client::with_options(options).expect("client");
        Some((MongoStore::new(client.database(&db)), seen))
    }

    /// The commands a store operation sent since the last call, ignoring the driver's own
    /// handshakes.
    fn sent(seen: &Arc<adam_cell::Cell<Vec<String>>>) -> Vec<String> {
        seen.with(|names| {
            let taken = names.clone();
            names.clear();
            taken
                .into_iter()
                .filter(|name| {
                    !matches!(
                        name.as_str(),
                        "hello" | "isMaster" | "ismaster" | "ping" | "endSessions"
                    )
                })
                .collect()
        })
    }

    /// A journaled step is `journal_get` (one read) plus `journal_put`. `journal_put` used to cost
    /// four round trips (read, run check, insert, run check); an upsert that returns the winner
    /// costs one write. The run is checked before the write, so a call for a run that is gone
    /// writes nothing, and once more after a first write, so a write that raced a purge removes
    /// itself (#753). A replay is the check before and the upsert: it wrote nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_journal_entry_is_one_write_and_the_checks_around_it() {
        let Some((store, seen)) = counted().await else {
            return;
        };
        store.migrate().await.expect("migrate");
        let run = store
            .create_run(NewRun::new("round-trip", json!({})))
            .await
            .expect("create");
        sent(&seen);

        let entry = store
            .journal_put(run.id, JournalEntry::ok(0, "tool", json!({"x": 1})))
            .await
            .expect("put");
        assert_eq!(entry.payload, json!({"x": 1}));
        let commands = sent(&seen);
        assert_eq!(
            commands,
            vec!["find", "findAndModify", "find"],
            "the check that the run lives, the upsert, and the check that it still lives"
        );

        // A replay writes nothing new: the winner's document comes back in the same round trip.
        let again = store
            .journal_put(run.id, JournalEntry::ok(0, "tool", json!({"x": 2})))
            .await
            .expect("put");
        assert_eq!(again.payload, json!({"x": 1}), "the first writer wins");
        let commands = sent(&seen);
        assert_eq!(
            commands,
            vec!["find", "findAndModify"],
            "a replay is the check and the one upsert: the winner comes back with it"
        );
        assert_eq!(
            store.journal_get(run.id, 0).await.unwrap().unwrap(),
            entry,
            "the stored entry is the first one"
        );
    }

    /// G1: a claim is one `findAndModify` per run it leases, and one more only when it asked for
    /// more than was due. There is no read of candidates and no read-back.
    #[tokio::test(flavor = "current_thread")]
    async fn a_claim_is_one_command_per_run() {
        let Some((store, seen)) = counted().await else {
            return;
        };
        store.migrate().await.expect("migrate");
        let agent = format!("claim-{}", Uuid::now_v7());
        for _ in 0..2 {
            store
                .create_run(NewRun::new(&agent, json!({})))
                .await
                .expect("create");
        }
        sent(&seen);
        let ttl = Duration::from_secs(30);
        let one = store
            .claim_due(
                std::slice::from_ref(&agent),
                "w",
                ClaimScope::Any,
                &[],
                now(),
                ttl,
                1,
            )
            .await
            .expect("claim");
        assert_eq!(one.len(), 1);
        assert_eq!(sent(&seen), vec!["findAndModify"]);
        let rest = store
            .claim_due(
                std::slice::from_ref(&agent),
                "w",
                ClaimScope::Pinned,
                &[],
                now(),
                ttl,
                5,
            )
            .await
            .expect("claim");
        assert_eq!(rest.len(), 1);
        assert_eq!(
            sent(&seen),
            vec!["findAndModify", "findAndModify"],
            "the second run, then the one that finds nothing"
        );
    }

    /// G1: the activity is one aggregation, not a count and a find.
    #[tokio::test(flavor = "current_thread")]
    async fn the_activity_is_one_aggregation() {
        let Some((store, seen)) = counted().await else {
            return;
        };
        store.migrate().await.expect("migrate");
        let agent = format!("activity-{}", Uuid::now_v7());
        store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        sent(&seen);
        let activity = store
            .activity(std::slice::from_ref(&agent), now())
            .await
            .expect("activity");
        assert_eq!(activity.busy, 0);
        assert!(activity.next_due_at.is_some());
        assert_eq!(sent(&seen), vec!["aggregate"]);
    }

    /// G1: putting a push configuration is one upsert and the check that its run still lives.
    #[tokio::test(flavor = "current_thread")]
    async fn a_push_configuration_is_one_upsert_and_one_check() {
        let Some((store, seen)) = counted().await else {
            return;
        };
        store.migrate().await.expect("migrate");
        let run = store
            .create_run(NewRun::new("push-trip", json!({})))
            .await
            .expect("create");
        sent(&seen);
        let config = NewPushConfig {
            run: run.id,
            id: "cfg".to_owned(),
            agent: "push-trip".to_owned(),
            owner: "me".to_owned(),
            config: json!({"url": "x"}),
            cursor: json!(null),
        };
        let first = store.push_put(config.clone()).await.expect("put");
        assert_eq!(first.version, 1);
        assert_eq!(sent(&seen), vec!["findAndModify", "find"]);
        let second = store.push_put(config).await.expect("put again");
        assert_eq!(
            second.version, 2,
            "a replaced configuration moves its version"
        );
        assert_eq!(sent(&seen), vec!["findAndModify", "find"]);
    }
}

#[cfg(test)]
mod time_tests {
    use super::*;

    /// BSON dates are milliseconds; a value before 1970 floors, as chrono's `timestamp_millis`
    /// did. `date` is the one encoder a raw `purge_blobs` cutoff reaches without `truncate_ms`
    /// first, so its own rule is pinned here.
    #[test]
    fn date_floors_before_the_epoch() {
        let at: Timestamp = "1969-12-31T23:59:59.999500Z".parse().expect("a timestamp");
        let Bson::DateTime(stored) = date(at) else {
            panic!("a timestamp is stored as a BSON date");
        };
        assert_eq!(stored.timestamp_millis(), -1);
    }
}

#[cfg(test)]
mod write_concern_tests {
    use mongodb::options::Acknowledgment;

    use super::*;

    /// A store acknowledges from the journal, and what the URI asked for stays.
    #[test]
    fn the_journal_is_added_and_the_uris_own_concern_is_kept() {
        let none = journaled(None);
        assert_eq!(none.journal, Some(true));
        assert_eq!(
            none.w, None,
            "no `w` is invented: the server's default applies"
        );

        let uri = WriteConcern::builder()
            .w(Acknowledgment::Majority)
            .w_timeout(Duration::from_secs(5))
            .journal(false)
            .build();
        let kept = journaled(Some(&uri));
        assert_eq!(kept.w, Some(Acknowledgment::Majority));
        assert_eq!(kept.w_timeout, Some(Duration::from_secs(5)));
        assert_eq!(
            kept.journal,
            Some(true),
            "`journal=false` is raised, never kept"
        );
    }
}

#[cfg(test)]
mod returned_value_tests {
    use super::*;
    use serde_json::json;

    async fn store() -> Option<MongoStore> {
        let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
        let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
        let store = MongoStore::connect(&uri, &db).await.expect("connect");
        store.migrate().await.expect("migrate");
        Some(store)
    }

    fn agent() -> String {
        format!("returned-{}", Uuid::now_v7().simple())
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_write_returns_the_cleaned_value_it_stored() {
        let Some(store) = store().await else { return };
        let agent = agent();

        let created = store
            .create_run(NewRun::new(
                &agent,
                json!({"nested": {"k\u{0}ey": ["a\u{0}b", {"deep": [1, 2, {"text": "x\u{0}y"}]}]}}),
            ))
            .await
            .unwrap();
        let want = json!({
            "nested": {"k\u{FFFD}ey": ["a\u{FFFD}b", {"deep": [1, 2, {"text": "x\u{FFFD}y"}]}]},
        });
        assert!(created.state.is_null(), "a write does not echo the state");
        assert_eq!(
            store.load_run(created.id).await.unwrap().unwrap().state,
            want,
            "the stored state is the cleaned one"
        );

        let committed = store
            .commit_run(
                created.id,
                created.version,
                RunUpdate::new(
                    RunStatus::Parked,
                    json!({"turn": 2, "log": ["ok", "bad\u{0}byte"]}),
                ),
            )
            .await
            .unwrap();
        assert!(committed.state.is_null());
        let stored = store.load_run(created.id).await.unwrap().unwrap();
        assert_eq!(
            stored.state,
            json!({"turn": 2, "log": ["ok", "bad\u{FFFD}byte"]})
        );
        assert_eq!(
            stored,
            RunRecord {
                state: stored.state.clone(),
                ..committed
            },
            "every other field of the returned record is the stored one"
        );

        let entry = store
            .journal_put(
                created.id,
                JournalEntry::ok(
                    0,
                    "tool",
                    json!({"out": "a\u{0}b", "nested": {"k\u{0}ey": [1, {"x": "y"}]}}),
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            entry.payload,
            json!({"out": "a\u{FFFD}b", "nested": {"k\u{FFFD}ey": [1, {"x": "y"}]}}),
            "a journal entry returns the payload it stored"
        );
        assert_eq!(
            entry,
            store.journal_get(created.id, 0).await.unwrap().unwrap(),
            "the returned entry is the stored one"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_write_returns_a_large_value_without_converting_it_back() {
        let Some(store) = store().await else { return };
        let agent = agent();

        let big = json!({"blob": "x".repeat(1024 * 1024), "nested": {"turn": 1}});
        let before = conversion_counter::calls();
        let created = store
            .create_run(NewRun::new(&agent, big.clone()))
            .await
            .unwrap();
        assert_eq!(
            conversion_counter::calls() - before,
            0,
            "create_run converts nothing back"
        );
        assert!(created.state.is_null(), "a write does not echo the state");
        assert_eq!(
            store.load_run(created.id).await.unwrap().unwrap().state,
            big
        );

        // A read does convert, so a counter that never moved would fail here.
        let before = conversion_counter::calls();
        let loaded = store.load_run(created.id).await.unwrap().unwrap();
        assert_eq!(
            conversion_counter::calls() - before,
            1,
            "load_run converts the stored state once"
        );
        assert_eq!(loaded.state, big);

        let next = json!({"blob": "y".repeat(1024 * 1024), "nested": {"turn": 2}});
        let before = conversion_counter::calls();
        let committed = store
            .commit_run(
                created.id,
                created.version,
                RunUpdate::new(RunStatus::Runnable, next.clone()),
            )
            .await
            .unwrap();
        // The projected pre-read leaves the old state out and the record it returns adds none.
        assert_eq!(
            conversion_counter::calls() - before,
            0,
            "commit_run converts neither the old state nor the new one"
        );
        assert!(committed.state.is_null());
        let stored = store.load_run(created.id).await.unwrap().unwrap();
        assert_eq!(stored.state, next);
        assert_eq!(
            stored,
            RunRecord {
                state: stored.state.clone(),
                ..committed
            }
        );

        let payload = json!({"content": "z".repeat(1024 * 1024)});
        let before = conversion_counter::calls();
        let entry = store
            .journal_put(created.id, JournalEntry::ok(0, "tool", payload.clone()))
            .await
            .unwrap();
        assert_eq!(
            conversion_counter::calls() - before,
            0,
            "journal_put converts nothing back"
        );
        assert_eq!(entry.payload, payload);

        let before = conversion_counter::calls();
        let got = store.journal_get(created.id, 0).await.unwrap().unwrap();
        assert_eq!(
            conversion_counter::calls() - before,
            1,
            "journal_get converts the stored payload once"
        );
        assert_eq!(got, entry);
    }
}

#[cfg(test)]
mod body_insert_tests {
    use super::body_insert_is_complete;

    /// The completeness check counts a duplicate key as a row that is there, and nothing else: a
    /// partial insert must fail the check so the commit aborts before the CAS.
    #[test]
    fn a_body_insert_is_complete_only_when_every_row_landed() {
        assert!(body_insert_is_complete(3, 0, 3), "all inserted");
        assert!(
            body_insert_is_complete(2, 1, 3),
            "two inserted and one already there"
        );
        assert!(body_insert_is_complete(0, 3, 3), "a retry of the whole set");
        assert!(
            !body_insert_is_complete(2, 0, 3),
            "one row missing, nothing accounts for it"
        );
        assert!(
            !body_insert_is_complete(1, 1, 3),
            "one row landed, one duplicate, one lost"
        );
        assert!(!body_insert_is_complete(3, 1, 3), "more rows than asked");
    }
}

#[cfg(test)]
mod body_loser_tests {
    use adam_core::store::now;
    use adam_core::{BlobId, BodyRow, BodyWrite, NewRun, RunStatus, RunUpdate};
    use serde_json::json;

    use super::*;

    async fn store() -> Option<(MongoStore, String)> {
        let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
        let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
        let prefix = format!("s2a_loser_{}_", &Uuid::new_v4().simple().to_string()[..12]);
        let store = MongoStore::connect(&uri, &db)
            .await
            .expect("connect")
            .with_collection_prefix(&prefix)
            .expect("prefix");
        store.migrate().await.expect("migrate");
        Some((store, prefix))
    }

    async fn clean(store: &MongoStore, prefix: &str) {
        for name in [
            "runs", "journal", "push", "blob", "run_blob", "body", "meta",
        ] {
            let _ = store
                .database()
                .collection::<Document>(&format!("{prefix}{name}"))
                .drop()
                .await;
        }
    }

    /// A head naming generation `generation` with `len` rows and one file artifact, `digest`.
    fn head(generation: Uuid, len: u32, digest: &BlobId) -> serde_json::Value {
        json!({
            "v": 5,
            "agent": {},
            "body": {"generation": generation.to_string(), "len": len},
            "artifacts": [{
                "name": "chart",
                "data": null,
                "file": {"filename": "c.svg", "digest": digest.as_str(), "size": 1},
            }],
        })
    }

    /// A loser's rows are deleted; a row the winner's head names is kept, and a reference the
    /// winner's head names survives.
    #[tokio::test(flavor = "current_thread")]
    async fn the_loser_rows_and_refs_are_deleted_but_what_the_head_names_is_kept() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("loser-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let writer = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let other = BlobId::from_hex(&"b".repeat(64)).expect("a digest");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(generation, 2, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("winner"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("kept"),
                            },
                        ],
                        writer,
                    }),
            )
            .await
            .expect("commit");
        // The loser's rows (an append it inserted before losing) and refs.
        let loser = Uuid::new_v4();
        let rows = [2_u32, 3]
            .into_iter()
            .map(|idx| {
                body_doc(
                    run.id,
                    generation,
                    loser,
                    &BodyRow {
                        idx,
                        message: json!(format!("loser {idx}")),
                    },
                    now(),
                )
                .expect("a row")
            })
            .collect::<Vec<_>>();
        store
            .body
            .insert_many(&rows)
            .await
            .expect("insert the loser rows");
        let added = store
            .insert_run_blobs(run.id, &[digest.clone(), other.clone()], Uuid::new_v4())
            .await
            .expect("refs");

        store
            .delete_loser(run.id, Some((generation, loser)), &added)
            .await
            .expect("delete the loser");
        let rows = store.body_list(run.id, generation).await.expect("rows");
        assert_eq!(rows.len(), 2, "the loser's rows went, the winner's stayed");
        let refs: Vec<Document> = store
            .run_blobs
            .find(doc! { "run_id": uuid(run.id) })
            .await
            .expect("refs")
            .try_collect()
            .await
            .expect("refs");
        let digests: Vec<&str> = refs
            .iter()
            .filter_map(|doc| doc.get_str("digest").ok())
            .collect();
        assert!(
            digests.contains(&digest.as_str()),
            "the head's digest is kept"
        );
        assert!(
            !digests.contains(&other.as_str()),
            "the loser's other ref went"
        );

        // A row the winner's head names is never deleted, even with the loser's writer.
        let rows = [2_u32, 3]
            .into_iter()
            .map(|idx| {
                body_doc(
                    run.id,
                    generation,
                    loser,
                    &BodyRow {
                        idx,
                        message: json!(format!("named {idx}")),
                    },
                    now(),
                )
                .expect("a row")
            })
            .collect::<Vec<_>>();
        store
            .body
            .insert_many(&rows)
            .await
            .expect("insert the named rows");
        store
            .runs
            .update_one(
                doc! { "_id": uuid(run.id) },
                doc! { "$set": { "head.body.len": 4_i64, "version": 3_i64 } },
            )
            .await
            .expect("the winner names four rows, and a headless commit made the head stale");
        store
            .delete_loser(run.id, Some((generation, loser)), &[])
            .await
            .expect("delete the loser again");
        assert_eq!(
            store
                .body_list(run.id, generation)
                .await
                .expect("rows")
                .len(),
            4,
            "a row the winner's head names is kept"
        );
        clean(&store, &prefix).await;
    }

    /// A lost CAS with no body still cleans the references it inserted: a v4 commit's refs are
    /// not left behind by a loser.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lost_cas_without_a_body_cleans_its_refs() {
        use std::sync::Arc;

        use tokio::sync::Notify;

        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("race-{}", Uuid::new_v4().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let loser = RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "loser": true}))
            .blobs(vec![digest.clone()]);
        let started = Arc::new(Notify::new());
        let done = Arc::new(Notify::new());
        store.set_before_cas(BeforeCas(Arc::new({
            let started = started.clone();
            let done = done.clone();
            move || {
                let started = started.clone();
                let done = done.clone();
                Box::pin(async move {
                    started.notify_one();
                    done.notified().await;
                })
            }
        })));
        let winner_task = tokio::spawn({
            let store = store.clone();
            let started = started.clone();
            let done = done.clone();
            async move {
                started.notified().await;
                let result = store
                    .commit_run(
                        run.id,
                        1,
                        RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "winner": true})),
                    )
                    .await;
                done.notify_one();
                result
            }
        });
        let loser_result = store.commit_run(run.id, 1, loser).await;
        let winner_result = winner_task.await.expect("the winner task");
        assert!(winner_result.is_ok(), "the winner committed");
        assert!(
            matches!(loser_result, Err(StoreError::Conflict { .. })),
            "the loser lost the CAS: {loser_result:?}"
        );
        let refs: Vec<Document> = store
            .run_blobs
            .find(doc! { "run_id": uuid(run.id) })
            .await
            .expect("refs")
            .try_collect()
            .await
            .expect("refs");
        assert!(
            refs.is_empty(),
            "the loser's reference went with its lost CAS"
        );
        clean(&store, &prefix).await;
    }

    /// A duplicate slot written by **another**, live attempt is not this attempt's retry: the
    /// commit is a conflict, so it cannot win the CAS naming the other attempt's messages.
    #[tokio::test(flavor = "current_thread")]
    async fn a_live_foreign_writer_at_a_duplicate_slot_is_a_conflict() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("foreign-{}", Uuid::new_v4().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let foreign = Uuid::new_v4();
        let rows = [0_u32, 1]
            .into_iter()
            .map(|idx| {
                body_doc(
                    run.id,
                    generation,
                    foreign,
                    &BodyRow {
                        idx,
                        message: json!(format!("foreign {idx}")),
                    },
                    now(),
                )
                .expect("a row")
            })
            .collect::<Vec<_>>();
        store
            .body
            .insert_many(&rows)
            .await
            .expect("the foreign rows");
        let loser = Uuid::new_v4();
        let err = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(
                        generation,
                        2,
                        &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                    ))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("loser 0"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("loser 1"),
                            },
                        ],
                        writer: loser,
                    }),
            )
            .await
            .expect_err("a foreign writer's slot is not a retry");
        assert!(
            matches!(err, StoreError::Conflict { .. }),
            "the duplicate is a conflict: {err:?}"
        );
        let loaded = store
            .load_run(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(loaded.version, 1, "the CAS did not run");
        assert_eq!(
            store
                .body_list(run.id, generation)
                .await
                .expect("rows")
                .len(),
            2,
            "the foreign attempt's rows are untouched"
        );
        let doc = store
            .runs
            .find_one(doc! { "_id": uuid(run.id) })
            .await
            .expect("find")
            .expect("the run");
        assert!(doc.get("head").is_none(), "no head names the foreign rows");
        clean(&store, &prefix).await;
    }

    /// A foreign attempt that wrote the same messages at the attempted slots is adopted: the
    /// commit proceeds to the CAS, the rows keep their first writer, and the head names them.
    #[tokio::test(flavor = "current_thread")]
    async fn an_identical_foreign_row_is_adopted() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("adopt-{}", Uuid::new_v4().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let foreign = Uuid::new_v4();
        let rows = [0_u32, 1]
            .into_iter()
            .map(|idx| {
                body_doc(
                    run.id,
                    generation,
                    foreign,
                    &BodyRow {
                        idx,
                        message: json!(format!("message {idx}")),
                    },
                    now(),
                )
                .expect("a row")
            })
            .collect::<Vec<_>>();
        store
            .body
            .insert_many(&rows)
            .await
            .expect("the foreign rows");
        let committed = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(
                        generation,
                        2,
                        &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                    ))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("message 0"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("message 1"),
                            },
                        ],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("the identical rows are adopted");
        assert_eq!(committed.version, 2, "the CAS ran");
        assert_eq!(
            store
                .body_list(run.id, generation)
                .await
                .expect("rows")
                .len(),
            2,
            "the adopted rows are the generation"
        );
        let stored = store
            .body
            .find_one(doc! { "_id": body_id(run.id, generation, 0) })
            .await
            .expect("find")
            .expect("the row");
        assert_eq!(
            stored.get("writer"),
            Some(&generation_uuid(foreign)),
            "an adopted row is not rewritten with this attempt's writer"
        );
        let served = store
            .load_head(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(served.state["body"]["len"], 2);
        clean(&store, &prefix).await;
    }

    /// A differing foreign row older than the orphan grace is collected and the commit proceeds;
    /// the next commit at the new version succeeds too, so the run is not wedged.
    #[tokio::test(flavor = "current_thread")]
    async fn an_orphaned_foreign_row_is_collected_and_the_run_moves_on() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("orphan-{}", Uuid::new_v4().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let old = now() - BODY_ORPHAN_GRACE - SignedDuration::from_mins(1);
        let rows = [0_u32, 1]
            .into_iter()
            .map(|idx| {
                body_doc(
                    run.id,
                    generation,
                    Uuid::new_v4(),
                    &BodyRow {
                        idx,
                        message: json!(format!("dead {idx}")),
                    },
                    old,
                )
                .expect("a row")
            })
            .collect::<Vec<_>>();
        store
            .body
            .insert_many(&rows)
            .await
            .expect("the dead attempt's rows");
        let committed = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(
                        generation,
                        2,
                        &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                    ))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("ours 0"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("ours 1"),
                            },
                        ],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("the orphan is collected");
        assert_eq!(committed.version, 2, "the CAS ran after the collection");
        let stored = store.body_list(run.id, generation).await.expect("rows");
        assert_eq!(
            stored.iter().map(|row| &row.message).collect::<Vec<_>>(),
            vec![&json!("ours 0"), &json!("ours 1")],
            "the dead attempt's rows went and this attempt's are there"
        );
        let next = store
            .commit_run(
                run.id,
                committed.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 2})),
            )
            .await
            .expect("a second commit at the new version");
        assert_eq!(next.version, 3, "the run is not wedged");
        // A split after the orphan collection still writes a complete transcript. The headless
        // commit made the head stale, so this one compacts into a new generation: the appended row
        // and the two the orphan collection left are all there.
        let split = store
            .commit_run(
                run.id,
                next.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 3}))
                    .head(head(
                        generation,
                        3,
                        &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                    ))
                    .body(BodyWrite {
                        generation: None,
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("ours 0"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("ours 1"),
                            },
                            BodyRow {
                                idx: 2,
                                message: json!("ours 2"),
                            },
                        ],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("a split after the orphan collection");
        assert_eq!(split.version, 4);
        let served = store
            .load_head(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(
            served.state["body"]["len"], 3,
            "the transcript gained one row"
        );
        let appended = Uuid::parse_str(
            served.state["body"]["generation"]
                .as_str()
                .expect("the store resolved a generation"),
        )
        .expect("a uuid");
        assert_eq!(
            store.body_list(run.id, appended).await.expect("rows").len(),
            3,
            "the generation holds the two rows the orphan collection left and the appended one"
        );
        clean(&store, &prefix).await;
    }

    /// A live foreign conflict reports the version the run reached, not the one this attempt
    /// expected: a winner commits between this attempt's context read and its body insert.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_live_foreign_conflict_reports_the_version_the_run_reached() {
        use std::sync::Arc;

        use tokio::sync::Notify;

        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("actual-{}", Uuid::new_v4().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let started = Arc::new(Notify::new());
        let done = Arc::new(Notify::new());
        store.set_before_body_insert(BeforeCas(Arc::new({
            let started = started.clone();
            let done = done.clone();
            move || {
                let started = started.clone();
                let done = done.clone();
                Box::pin(async move {
                    started.notify_one();
                    done.notified().await;
                })
            }
        })));
        let winner_digest = digest.clone();
        let winner_task = tokio::spawn({
            let store = store.clone();
            let started = started.clone();
            let done = done.clone();
            async move {
                started.notified().await;
                let result = store
                    .commit_run(
                        run.id,
                        1,
                        RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "winner": true}))
                            .head(head(generation, 1, &winner_digest))
                            .body(BodyWrite {
                                generation: Some(generation),
                                rows: vec![BodyRow {
                                    idx: 0,
                                    message: json!("winner"),
                                }],
                                writer: Uuid::new_v4(),
                            }),
                    )
                    .await;
                done.notify_one();
                result
            }
        });
        let loser = store
            .commit_run(
                run.id,
                1,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "loser": true}))
                    .head(head(generation, 1, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![BodyRow {
                            idx: 0,
                            message: json!("loser"),
                        }],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await;
        let winner = winner_task.await.expect("the winner task");
        assert!(winner.is_ok(), "the winner committed: {winner:?}");
        match loser {
            Err(StoreError::Conflict {
                run: id,
                expected,
                actual,
            }) => {
                assert_eq!(id, run.id);
                assert_eq!(expected, 1);
                assert_eq!(
                    actual, 2,
                    "the conflict reports the version the run reached"
                );
            }
            other => panic!("the loser is a conflict: {other:?}"),
        }
        assert_eq!(
            store.body_list(run.id, generation).await.expect("rows"),
            vec![BodyRow {
                idx: 0,
                message: json!("winner"),
            }],
            "the winner's row is the one the generation holds"
        );
        clean(&store, &prefix).await;
    }

    /// Force a real lost race: the loser inserts its rows and refs, a hook lets the winner commit
    /// in the gap, and the loser's CAS fails. The loser's rows and refs must be deleted, and the
    /// winner's must survive.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_loser_path_cleans_its_rows_and_refs() {
        use std::sync::Arc;

        use tokio::sync::Notify;

        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("race-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let winner_digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let loser_digest = BlobId::from_hex(&"b".repeat(64)).expect("a digest");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(generation, 2, &winner_digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("winner"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("kept"),
                            },
                        ],
                        writer: Uuid::new_v4(),
                    })
                    .blobs(vec![winner_digest.clone()]),
            )
            .await
            .expect("the first split");
        let loser_generation = Uuid::new_v4();
        let loser_writer = Uuid::new_v4();
        let loser = RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "loser": true}))
            .head(head(loser_generation, 2, &loser_digest))
            .body(BodyWrite {
                generation: Some(loser_generation),
                rows: vec![
                    BodyRow {
                        idx: 0,
                        message: json!("loser"),
                    },
                    BodyRow {
                        idx: 1,
                        message: json!("lost"),
                    },
                ],
                writer: loser_writer,
            })
            .blobs(vec![loser_digest.clone()]);
        let winner = RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "winner": true}))
            .head(head(generation, 4, &winner_digest))
            .body(BodyWrite {
                generation: None,
                rows: vec![
                    BodyRow {
                        idx: 0,
                        message: json!("winner"),
                    },
                    BodyRow {
                        idx: 1,
                        message: json!("kept"),
                    },
                    BodyRow {
                        idx: 2,
                        message: json!("more"),
                    },
                    BodyRow {
                        idx: 3,
                        message: json!("rows"),
                    },
                ],
                writer: Uuid::new_v4(),
            })
            .blobs(vec![winner_digest.clone()]);
        let started = Arc::new(Notify::new());
        let done = Arc::new(Notify::new());
        store.set_before_cas(BeforeCas(Arc::new({
            let started = started.clone();
            let done = done.clone();
            move || {
                let started = started.clone();
                let done = done.clone();
                Box::pin(async move {
                    started.notify_one();
                    done.notified().await;
                })
            }
        })));
        let winner_task = tokio::spawn({
            let store = store.clone();
            let started = started.clone();
            let done = done.clone();
            async move {
                started.notified().await;
                let result = store.commit_run(run.id, 2, winner).await;
                done.notify_one();
                result
            }
        });
        let loser_result = store.commit_run(run.id, 2, loser).await;
        let winner_result = winner_task.await.expect("the winner task");
        assert!(winner_result.is_ok(), "the winner committed");
        assert!(
            matches!(loser_result, Err(StoreError::Conflict { .. })),
            "the loser lost the CAS: {loser_result:?}"
        );
        assert!(
            store
                .body_list(run.id, loser_generation)
                .await
                .expect("rows")
                .is_empty(),
            "the loser's rows are gone"
        );
        assert_eq!(
            store
                .body_list(run.id, generation)
                .await
                .expect("rows")
                .len(),
            4,
            "the winner's rows survive"
        );
        let refs: Vec<Document> = store
            .run_blobs
            .find(doc! { "run_id": uuid(run.id) })
            .await
            .expect("refs")
            .try_collect()
            .await
            .expect("refs");
        let digests: Vec<&str> = refs
            .iter()
            .filter_map(|doc| doc.get_str("digest").ok())
            .collect();
        assert!(
            digests.contains(&winner_digest.as_str()),
            "the winner's ref stays"
        );
        assert!(
            !digests.contains(&loser_digest.as_str()),
            "the loser's ref went"
        );
        clean(&store, &prefix).await;
    }

    /// A loser that appends past the winner's `len` is deleted; the winner's rows (below its
    /// head's `len`) survive.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_loser_past_the_winners_len_is_removed() {
        use std::sync::Arc;

        use tokio::sync::Notify;

        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("race-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(generation, 2, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![
                            BodyRow {
                                idx: 0,
                                message: json!("winner"),
                            },
                            BodyRow {
                                idx: 1,
                                message: json!("kept"),
                            },
                        ],
                        writer: Uuid::new_v4(),
                    })
                    .blobs(vec![digest.clone()]),
            )
            .await
            .expect("the first split");
        let loser = RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "loser": true})).body(
            BodyWrite {
                generation: None,
                rows: vec![
                    BodyRow {
                        idx: 0,
                        message: json!("winner"),
                    },
                    BodyRow {
                        idx: 1,
                        message: json!("kept"),
                    },
                    BodyRow {
                        idx: 2,
                        message: json!("loser"),
                    },
                    BodyRow {
                        idx: 3,
                        message: json!("lost"),
                    },
                ],
                writer: Uuid::new_v4(),
            },
        );
        let started = Arc::new(Notify::new());
        let done = Arc::new(Notify::new());
        store.set_before_cas(BeforeCas(Arc::new({
            let started = started.clone();
            let done = done.clone();
            move || {
                let started = started.clone();
                let done = done.clone();
                Box::pin(async move {
                    started.notify_one();
                    done.notified().await;
                })
            }
        })));
        let winner_task = tokio::spawn({
            let store = store.clone();
            let started = started.clone();
            let done = done.clone();
            async move {
                started.notified().await;
                // A delivery's shape: no head, no body, just the version.
                let result = store
                    .commit_run(
                        run.id,
                        2,
                        RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "late": true})),
                    )
                    .await;
                done.notify_one();
                result
            }
        });
        let loser_result = store.commit_run(run.id, 2, loser).await;
        let winner_result = winner_task.await.expect("the winner task");
        assert!(winner_result.is_ok(), "the winner committed");
        assert!(
            matches!(loser_result, Err(StoreError::Conflict { .. })),
            "the loser lost the CAS: {loser_result:?}"
        );
        assert_eq!(
            store
                .body_list(run.id, generation)
                .await
                .expect("rows")
                .len(),
            2,
            "the loser's rows past the winner's len are gone, the winner's stay"
        );
        clean(&store, &prefix).await;
    }

    /// The commit context projects only the head's `body`, not its agent or artifacts.
    #[tokio::test(flavor = "current_thread")]
    async fn the_commit_context_reads_only_the_heads_body() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("context-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(generation, 1, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![BodyRow {
                            idx: 0,
                            message: json!("one"),
                        }],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("commit");
        let current = store
            .commit_context(run.id)
            .await
            .expect("context")
            .expect("the run");
        let head = current.head.expect("the head");
        assert!(head.get("body").is_some(), "the body is projected");
        assert!(
            head.get("agent").is_none(),
            "the head's agent is not transferred on every commit"
        );
        assert!(
            head.get("artifacts").is_none(),
            "the head's artifacts are not transferred on every commit"
        );
        clean(&store, &prefix).await;
    }

    /// A current head is served from one projected read: the `state` a v4 run may still carry
    /// (here 12 MB) is not part of the answer, and the record's own fields are right.
    #[tokio::test(flavor = "current_thread")]
    async fn a_current_head_is_served_without_the_state() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("head-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({"small": true})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let big = json!({"v": 1, "agent": {"big": "x".repeat(12 * 1024 * 1024)}});
        let committed = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, big)
                    .head(head(generation, 0, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: Vec::new(),
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("commit");

        let served = store
            .load_head(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(served.id, run.id);
        assert_eq!(served.agent, agent);
        assert_eq!(served.status, RunStatus::Runnable);
        assert_eq!(served.version, committed.version);
        assert_eq!(served.state["v"], 5, "the head is served");
        assert_eq!(served.state["body"]["len"], 0);
        assert!(
            served.state.get("big").is_none(),
            "the v4 state's bytes are not in the answer"
        );
        let bytes = serde_json::to_vec(&served.state).expect("json").len();
        assert!(bytes < 2 * 1024, "the head is small: {bytes} bytes");
        clean(&store, &prefix).await;
    }

    /// A stale head (a headless commit since) is not served: the second, full read returns the
    /// whole state, 12 MB of it included.
    #[tokio::test(flavor = "current_thread")]
    async fn a_stale_head_reads_the_whole_state() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("stale-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let with_head = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                    .head(head(generation, 1, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![BodyRow {
                            idx: 0,
                            message: json!("one"),
                        }],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("commit");
        // A headless commit: the head stays at the previous version, the state moves on.
        let big = json!({"v": 1, "agent": {"big": "x".repeat(12 * 1024 * 1024)}});
        let stale = store
            .commit_run(
                run.id,
                with_head.version,
                RunUpdate::new(RunStatus::Parked, big.clone()),
            )
            .await
            .expect("the headless commit");

        let served = store
            .load_head(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(served.version, stale.version);
        assert_eq!(served.status, RunStatus::Parked);
        assert_eq!(served.state, big, "the whole state is served");
        clean(&store, &prefix).await;
    }

    /// `"head": null` is not a head, even at the current version: the whole state is served.
    #[tokio::test(flavor = "current_thread")]
    async fn a_null_head_falls_back_to_the_whole_state() {
        let Some((store, prefix)) = store().await else {
            return;
        };
        let agent = format!("null-head-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({"start": true})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let state = json!({"v": 1, "agent": {"turn": 1}});
        let committed = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, state.clone())
                    .head(head(generation, 0, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: Vec::new(),
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("commit");
        // The document a hand-written or migrated run can hold: the version says the head is
        // current, but the head itself is null.
        store
            .runs
            .update_one(
                doc! { "_id": uuid(run.id) },
                doc! { "$set": { "head": Bson::Null } },
            )
            .await
            .expect("the null head");

        let served = store
            .load_head(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(served.version, committed.version);
        assert_eq!(served.state, state, "the whole state, not null");
        clean(&store, &prefix).await;
    }

    /// The current-head path is one projected `find`: `state` is never asked for, so a v4 state a
    /// run still carries is not transferred. The driver's command monitor is the witness.
    #[tokio::test(flavor = "current_thread")]
    async fn load_head_projects_the_head_and_never_the_state() {
        use std::sync::Arc;

        use mongodb::Client;
        use mongodb::event::EventHandler;
        use mongodb::event::command::CommandEvent;
        use mongodb::options::ClientOptions;

        let Some(uri) = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI") else {
            return;
        };
        let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
        let prefix = format!("head_proj_{}_", &Uuid::new_v4().simple().to_string()[..12]);
        let seen: Arc<adam_cell::Cell<Vec<Document>>> = Arc::default();
        let recorder = seen.clone();
        let mut options = ClientOptions::parse(&uri).await.expect("options");
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(started) = event {
                recorder.with(|state| state.push(started.command));
            }
        }));
        let client = Client::with_options(options).expect("client");
        let store = MongoStore::new(client.database(&db))
            .with_collection_prefix(&prefix)
            .expect("prefix");
        store.migrate().await.expect("migrate");

        let agent = format!("proj-{}", Uuid::now_v7().simple());
        let run = store
            .create_run(NewRun::new(&agent, json!({"small": true})))
            .await
            .expect("create");
        let generation = Uuid::new_v4();
        let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
        let big = json!({"v": 1, "agent": {"big": "x".repeat(12 * 1024 * 1024)}});
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, big)
                    .head(head(generation, 0, &digest))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: Vec::new(),
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .expect("commit");

        seen.with(|state| state.clear());
        let served = store
            .load_head(run.id)
            .await
            .expect("load")
            .expect("the run");
        assert_eq!(served.state["v"], 5, "the head is served");

        // Take the guard, copy what the assertions need, and release it before the await below
        // (the command handler locks the same mutex).
        let (finds, state, head, head_version) = {
            seen.with(|commands| {
                let runs = format!("{prefix}runs");
                let finds: Vec<&Document> = commands
                    .iter()
                    .filter(|c| c.get_str("find").ok() == Some(runs.as_str()))
                    .collect();
                let projection = finds
                    .first()
                    .and_then(|c| c.get_document("projection").ok());
                (
                    finds.len(),
                    projection.and_then(|p| p.get_i32("state").ok()),
                    projection.and_then(|p| p.get_i32("head").ok()),
                    projection.and_then(|p| p.get_i32("head_version").ok()),
                )
            })
        };
        assert_eq!(finds, 1, "one find for the current head");
        assert_eq!(state, None, "state is never asked for");
        assert_eq!(head, Some(1));
        assert_eq!(head_version, Some(1));
        clean(&store, &prefix).await;
    }
}

#[cfg(test)]
mod blob_sweep_tests {
    use std::sync::Arc;

    use mongodb::event::EventHandler;
    use mongodb::event::command::CommandEvent;
    use mongodb::options::ClientOptions;
    use serde_json::json;

    use super::*;

    /// A store over its own collections whose client records every command it starts.
    async fn recorded() -> Option<(MongoStore, String, Arc<adam_cell::Cell<Vec<Document>>>)> {
        let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
        let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
        let prefix = format!("sweep_{}_", &Uuid::new_v4().simple().to_string()[..12]);
        let seen: Arc<adam_cell::Cell<Vec<Document>>> = Arc::default();
        let recorder = seen.clone();
        let mut options = ClientOptions::parse(&uri).await.expect("options");
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(started) = event {
                recorder.with(|state| state.push(started.command));
            }
        }));
        let client = Client::with_options(options).expect("client");
        let store = MongoStore::new(client.database(&db))
            .with_collection_prefix(&prefix)
            .expect("prefix");
        store.migrate().await.expect("migrate");
        Some((store, prefix, seen))
    }

    async fn clean(store: &MongoStore, prefix: &str) {
        for name in [
            "runs", "journal", "push", "blob", "run_blob", "body", "meta",
        ] {
            let _ = store
                .database()
                .collection::<Document>(&format!("{prefix}{name}"))
                .drop()
                .await;
        }
    }

    fn digest(n: u32) -> BlobId {
        BlobId::from_hex(&format!("{n:064x}")).expect("a digest")
    }

    fn later() -> Timestamp {
        now() + SignedDuration::from_secs(3600)
    }

    async fn marked(store: &MongoStore) -> u64 {
        store
            .blobs
            .count_documents(doc! { BLOB_MARK: { "$exists": true } })
            .await
            .expect("count")
    }

    /// The point of the marker: a sweep reads the blobs that may be orphans, not every blob. After
    /// one sweep has cleared the referenced blobs the next reads nothing (one `find`, no reference
    /// check, no write), however many blobs are stored; releasing the references (a purge) makes
    /// exactly those blobs candidates again.
    #[tokio::test(flavor = "current_thread")]
    async fn a_sweep_reads_only_the_candidates() {
        let Some((store, prefix, seen)) = recorded().await else {
            return;
        };
        let blobs: Vec<BlobId> = (0..40).map(digest).collect();
        for blob in &blobs {
            store.put_blob(blob, b"bytes").await.expect("put");
        }
        assert_eq!(marked(&store).await, 40, "a stored blob is a candidate");
        let run = store
            .create_run(NewRun::new("sweep-agent", json!({})))
            .await
            .expect("create");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Done, json!({})).blobs(blobs[..30].to_vec()),
            )
            .await
            .expect("commit");

        assert_eq!(
            store.purge_blobs(later()).await.expect("sweep"),
            10,
            "the ten blobs no run names went"
        );
        assert_eq!(marked(&store).await, 0, "the referenced blobs are cleared");
        assert_eq!(store.blobs.count_documents(doc! {}).await.expect("n"), 30);

        seen.with(|state| state.clear());
        assert_eq!(store.purge_blobs(later()).await.expect("sweep"), 0);
        let commands = seen.with(std::mem::take);
        let names: Vec<&str> = commands
            .iter()
            .filter_map(|command| command.keys().next().map(String::as_str))
            .filter(|name| !matches!(*name, "hello" | "isMaster" | "ismaster" | "ping"))
            .collect();
        assert_eq!(
            names,
            vec!["find"],
            "a sweep with no candidate is one read of the candidates: no reference check, no write"
        );
        assert!(
            commands.iter().any(|command| command.contains_key("hint")),
            "the candidates are read through their own index"
        );

        // Releasing the references makes their blobs candidates, and only them.
        assert_eq!(
            store
                .purge_finished("sweep-agent", later())
                .await
                .expect("purge"),
            1
        );
        assert_eq!(store.blobs.count_documents(doc! {}).await.expect("n"), 0);
        clean(&store, &prefix).await;
    }

    /// A blob a surviving run still names is never deleted, however it is marked: another run's
    /// reference keeps it when one run is purged.
    #[tokio::test(flavor = "current_thread")]
    async fn a_shared_blob_survives_the_purge_of_one_run() {
        let Some((store, prefix, _)) = recorded().await else {
            return;
        };
        let (shared, own) = (digest(1), digest(2));
        for blob in [&shared, &own] {
            store.put_blob(blob, b"bytes").await.expect("put");
        }
        let finished = store
            .create_run(NewRun::new("sweep-finished", json!({})))
            .await
            .expect("create");
        store
            .commit_run(
                finished.id,
                finished.version,
                RunUpdate::new(RunStatus::Done, json!({})).blobs(vec![shared.clone(), own.clone()]),
            )
            .await
            .expect("commit");
        let live = store
            .create_run(NewRun::new("sweep-live", json!({})))
            .await
            .expect("create");
        store
            .commit_run(
                live.id,
                live.version,
                RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![shared.clone()]),
            )
            .await
            .expect("commit");
        assert_eq!(store.purge_blobs(later()).await.expect("sweep"), 0);

        assert_eq!(
            store
                .purge_finished("sweep-finished", later())
                .await
                .expect("purge"),
            1
        );
        assert!(store.blob_stored(&shared).await.expect("stored"));
        assert!(!store.blob_stored(&own).await.expect("stored"));
        // The shared blob is a candidate again (its reference went) and the sweep cleared it
        // once more because the live run names it.
        assert_eq!(marked(&store).await, 0);
        clean(&store, &prefix).await;
    }

    /// A blob stored by version 5 has no marker; `migrate` marks it, so the first sweep examines it:
    /// the referenced one is kept and cleared, the orphan is deleted.
    #[tokio::test(flavor = "current_thread")]
    async fn blobs_of_the_previous_schema_are_swept_after_migrate() {
        let Some((store, prefix, _)) = recorded().await else {
            return;
        };
        let (kept, orphan) = (digest(10), digest(11));
        for blob in [&kept, &orphan] {
            store.put_blob(blob, b"bytes").await.expect("put");
        }
        let run = store
            .create_run(NewRun::new("sweep-legacy", json!({})))
            .await
            .expect("create");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![kept.clone()]),
            )
            .await
            .expect("commit");
        // Make the database look as version 5 left it: no marker, an older version.
        store
            .blobs
            .update_many(doc! {}, doc! { "$unset": { BLOB_MARK: "" } })
            .await
            .expect("unmark");
        store
            .meta
            .update_one(
                doc! { "_id": "schema_version" },
                doc! { "$set": { "value": 5 } },
            )
            .await
            .expect("version");
        assert_eq!(
            store.purge_blobs(later()).await.expect("sweep"),
            0,
            "an unmarked blob is invisible to the sweep: that is why migrate marks them"
        );

        store.migrate().await.expect("migrate");
        assert_eq!(marked(&store).await, 2, "migrate marked both");
        assert_eq!(store.purge_blobs(later()).await.expect("sweep"), 1);
        assert!(store.blob_stored(&kept).await.expect("stored"));
        assert!(!store.blob_stored(&orphan).await.expect("stored"));
        assert_eq!(marked(&store).await, 0);
        clean(&store, &prefix).await;
    }

    /// The sweep's delete is conditional on the token it read: a blob re-tokened in between (a
    /// commit pinning it, a purge releasing it) is left for the next sweep.
    #[tokio::test(flavor = "current_thread")]
    async fn a_commit_pins_the_candidates_it_references() {
        let Some((store, prefix, _)) = recorded().await else {
            return;
        };
        let blob = digest(20);
        store.put_blob(&blob, b"bytes").await.expect("put");
        let read = |store: &MongoStore| {
            let store = store.clone();
            async move {
                store
                    .blobs
                    .find_one(doc! { "_id": digest(20).as_str() })
                    .await
                    .expect("find")
                    .and_then(|doc| doc.get_str(BLOB_MARK).ok().map(str::to_owned))
            }
        };
        let before = read(&store).await.expect("a candidate");
        let run = store
            .create_run(NewRun::new("sweep-pin", json!({})))
            .await
            .expect("create");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![blob.clone()]),
            )
            .await
            .expect("commit");
        let after = read(&store).await.expect("still a candidate");
        assert_ne!(before, after, "the commit re-tokened the candidate");

        // A delete fenced by the stale token removes nothing.
        let stale = store
            .blobs
            .delete_many(doc! { "$or": [ { "_id": blob.as_str(), BLOB_MARK: &before } ] })
            .await
            .expect("delete");
        assert_eq!(stale.deleted_count, 0);
        assert!(store.blob_stored(&blob).await.expect("stored"));
        clean(&store, &prefix).await;
    }

    /// The sweep's steps and a commit, in the order a race could put them. The sweep read the
    /// candidate and found it unreferenced; then the whole commit runs; then the sweep's fenced
    /// delete. The commit's re-token changed the token, so the delete removes nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_commit_between_the_sweeps_check_and_its_delete_keeps_the_blob() {
        let Some((store, prefix, _)) = recorded().await else {
            return;
        };
        let blob = digest(30);
        store.put_blob(&blob, b"bytes").await.expect("put");
        let page = store.sweep_read(later(), None).await.expect("read");
        assert_eq!(page.entries.len(), 1);
        let referenced = store.sweep_check(&page).await.expect("check");
        assert!(referenced.is_empty(), "no run names it yet");

        let run = store
            .create_run(NewRun::new("sweep-race-a", json!({})))
            .await
            .expect("create");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![blob.clone()]),
            )
            .await
            .expect("the commit wins");

        assert_eq!(
            store
                .sweep_delete(&page, &referenced)
                .await
                .expect("delete"),
            0,
            "the token moved: the fenced delete matches nothing"
        );
        assert!(store.blob_stored(&blob).await.expect("stored"));
        assert_eq!(
            store
                .run_blobs
                .count_documents(doc! { "run_id": uuid(run.id) })
                .await
                .expect("count"),
            1
        );
        clean(&store, &prefix).await;
    }

    /// The other order: the sweep's delete lands after the commit inserted its reference and
    /// before it re-tokened. The commit finds the blob gone, undoes what it wrote and answers a
    /// conflict-class error: no run is committed naming a blob that is not there, and no reference
    /// is left dangling. Storing the blob again and retrying succeeds.
    #[tokio::test(flavor = "current_thread")]
    async fn a_delete_between_the_commits_insert_and_its_pin_fails_the_commit() {
        let Some((store, prefix, _)) = recorded().await else {
            return;
        };
        let blob = digest(31);
        store.put_blob(&blob, b"bytes").await.expect("put");
        let page = Arc::new(store.sweep_read(later(), None).await.expect("read"));
        let referenced = Arc::new(store.sweep_check(&page).await.expect("check"));
        let deleted = Arc::new(adam_cell::Cell::new(0_u64));
        store.set_before_pin(BeforeCas(Arc::new({
            let store = store.clone();
            let (page, referenced, deleted) = (page.clone(), referenced.clone(), deleted.clone());
            move || {
                let store = store.clone();
                let (page, referenced, deleted) =
                    (page.clone(), referenced.clone(), deleted.clone());
                Box::pin(async move {
                    let n = store
                        .sweep_delete(&page, &referenced)
                        .await
                        .expect("delete");
                    deleted.with(|count| *count += n);
                })
            }
        })));

        let run = store
            .create_run(NewRun::new("sweep-race-b", json!({})))
            .await
            .expect("create");
        let failed = store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Done, json!({"x": 1})).blobs(vec![blob.clone()]),
            )
            .await
            .expect_err("the blob was taken under the commit");
        assert_eq!(deleted.with(|count| *count), 1, "the sweep did delete it");
        assert_eq!(adam_error::Classify::class(&failed), ErrorClass::Conflict);
        assert!(adam_error::Classify::class(&failed).is_retryable());
        assert_eq!(
            store
                .run_blobs
                .count_documents(doc! { "run_id": uuid(run.id) })
                .await
                .expect("count"),
            0,
            "no dangling reference"
        );
        let after = store.load_run(run.id).await.expect("load").expect("exists");
        assert_eq!(after.version, run.version, "no run write happened");
        assert_eq!(after.status, RunStatus::Runnable);

        store.put_blob(&blob, b"bytes").await.expect("store again");
        store
            .commit_run(
                run.id,
                run.version,
                RunUpdate::new(RunStatus::Done, json!({"x": 1})).blobs(vec![blob.clone()]),
            )
            .await
            .expect("the retry commits");
        clean(&store, &prefix).await;
    }

    /// A put of a stored blob makes it ineligible until the cutoff passes the time of the put, and
    /// re-tokens it, so a sweep that read it before deletes nothing. `created_at` stays the first
    /// write.
    #[tokio::test(flavor = "current_thread")]
    async fn a_second_put_moves_the_blobs_eligibility() {
        let Some((store, prefix, _)) = recorded().await else {
            return;
        };
        let blob = digest(40);
        store.put_blob(&blob, b"bytes").await.expect("put");
        let first = store
            .blobs
            .find_one(doc! { "_id": blob.as_str() })
            .await
            .expect("find")
            .expect("stored");
        let stale = store.sweep_read(later(), None).await.expect("read");
        tokio::time::sleep(Duration::from_millis(30)).await;
        let cutoff = now();
        tokio::time::sleep(Duration::from_millis(30)).await;
        store.put_blob(&blob, b"bytes").await.expect("put again");

        assert!(
            store
                .sweep_read(cutoff, None)
                .await
                .expect("read")
                .entries
                .is_empty(),
            "put again after the cutoff: not eligible for it"
        );
        assert_eq!(
            store
                .sweep_read(later(), None)
                .await
                .expect("read")
                .entries
                .len(),
            1
        );
        assert_eq!(
            store
                .sweep_delete(&stale, &HashSet::new())
                .await
                .expect("delete"),
            0,
            "the sweep that read it before the put deletes nothing"
        );
        let second = store
            .blobs
            .find_one(doc! { "_id": blob.as_str() })
            .await
            .expect("find")
            .expect("stored");
        assert_eq!(
            first.get_datetime("created_at").unwrap(),
            second.get_datetime("created_at").unwrap(),
            "created_at is the first write"
        );
        clean(&store, &prefix).await;
    }
}

#[cfg(test)]
mod body_insert_error_tests {
    use mongodb::bson::{doc, from_document};
    use mongodb::error::{ErrorKind, InsertManyError};

    use super::body_insert_counts;

    fn insert_many(write_errors: bool, write_concern: bool) -> mongodb::error::Error {
        let mut document = doc! {};
        if write_errors {
            document.insert(
                "writeErrors",
                vec![doc! {
                    "index": 0_i32,
                    "code": 11000_i32,
                    "errmsg": "duplicate key",
                }],
            );
        }
        if write_concern {
            document.insert(
                "writeConcernError",
                doc! {
                    "code": 100_i32,
                    "codeName": "UnsatisfiableWriteConcern",
                    "errmsg": "not enough data-bearing nodes",
                },
            );
        }
        let error: InsertManyError = from_document(document).expect("an insert-many answer");
        mongodb::error::Error::from(ErrorKind::InsertMany(error))
    }

    /// A write-concern error is not a completeness answer, even when every write error is a
    /// duplicate: the write may or may not have landed, so the commit must abort.
    #[test]
    fn body_insert_counts_aborts_on_a_write_concern_error() {
        assert_eq!(
            body_insert_counts(&insert_many(true, true), 2),
            None,
            "a duplicate plus a write-concern failure is not complete"
        );
        assert_eq!(
            body_insert_counts(&insert_many(false, true), 2),
            None,
            "a write-concern failure alone is not complete"
        );
        assert_eq!(
            body_insert_counts(&insert_many(true, false), 2),
            Some((1, 1)),
            "a duplicate alone is a row that is already there"
        );
    }
}
