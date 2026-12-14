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
//! * Owner: a pinned claim (`ClaimScope::Pinned`) adds `owner: null or worker or an ended
//!   lease` to the same filter and `$set`s `owner` in the same update. `{ owner: null }` matches a missing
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

mod connection;
mod docs;
mod gc;
mod store_impl;

use self::connection::*;
use self::docs::*;
use self::gc::*;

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
mod tests;
