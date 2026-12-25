//! [`MongoEvidence`]: the L2 [`Evidence`] port over a MongoDB collection (ADR 0093 decision 3),
//! behind the `memory` feature.
//!
//! # One document per configured scope
//!
//! The records of one [`MemoryScope`] live **in one document**, keyed by the scope:
//!
//! ```text
//! { _id: "ev:<scope length>:<scope>", scope, wrote: "<token>",
//!   records: [ { promotion_id, l1_scope, record: { ...EvidenceRecord } }, ... ] }
//! ```
//!
//! The bound is per scope (`records_per_scope`), so the one place every writer of a scope meets is
//! the scope's document, and the bound lives where they meet, exactly as `MongoMemory`'s
//! audience limit does (a standalone `mongod` has no multi-document transaction). `submit` is one
//! `findOneAndUpdate` (upsert) with an update pipeline: the first stage decides, from the document as
//! it is when the write is applied, whether the submission is accepted (its key is held already, or
//! fewer than the limit are held) and writes the call's token to `wrote` if so; the second changes
//! `records` only when `wrote` is this call's token, replacing the record of the key. `gather` is
//! one `find` of the document, filtered on `last_observed` in Rust so the comparison is exact.
//!
//! `tombstones` holds the promotion ids the scope has forgotten. `forget` is one `findOneAndUpdate`
//! (upsert) that filters the problem's records out and adds its id to the set; `submit`'s first
//! stage refuses a tombstoned id (nothing is written, and the call answers the prepared record,
//! as the port says).
//!
//! The document is bounded: at the default bounds a record is a few KiB at most, so the default
//! 4096 records stay far under MongoDB's 16 MiB document limit. A deployment that raises the bound
//! past that gets MongoDB's own error, a `Backend` error, never a silent loss.
//!
//! The rules are [`prepare_evidence`]'s, the call every adapter makes.

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    Audience, DynEvidence, Evidence, EvidenceDraft, EvidenceRecord, EvidenceScopes,
    EvidenceSettings, MemoryError, MemoryResult, MemoryScope, PromotionId, prepare_evidence,
    sort_evidence_freshest_first,
};
use async_trait::async_trait;
use mongodb::bson::{Bson, Document, doc, from_document, to_document};
use mongodb::options::{ReturnDocument, UpdateModifications};
use mongodb::{Collection, Database};

/// The collection a deployment's evidence lives in.
pub const EVIDENCE_COLLECTION: &str = "adam_memory_evidence";

/// How many times a first write of a scope goes round after losing the race to create its document.
const CREATE_ATTEMPTS: usize = 3;

/// The L2 evidence over one MongoDB collection.
pub struct MongoEvidence {
    collection: Collection<Document>,
    settings: EvidenceSettings,
    scope: MemoryScope,
}

impl MongoEvidence {
    /// An evidence adapter over `database`'s `collection`, configured with `scope` and `settings`.
    ///
    /// # Errors
    ///
    /// A MongoDB error, when the collection cannot be described.
    pub fn new(
        database: &Database,
        collection: &str,
        settings: EvidenceSettings,
        scope: MemoryScope,
    ) -> Result<Self, mongodb::error::Error> {
        Ok(Self {
            collection: database.collection::<Document>(collection),
            settings,
            scope,
        })
    }

    /// Open the adapter from a connection string, the shape a deployment's `MEMORY_URL` takes.
    ///
    /// # Errors
    ///
    /// A MongoDB error, when the client cannot be built.
    pub async fn connect(
        uri: &str,
        database: &str,
        settings: EvidenceSettings,
        scope: MemoryScope,
    ) -> Result<Self, mongodb::error::Error> {
        let client = mongodb::Client::with_uri_str(uri).await?;
        Self::new(
            &client.database(database),
            EVIDENCE_COLLECTION,
            settings,
            scope,
        )
    }

    /// The scope it is configured with.
    #[must_use]
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }

    fn corrupt(&self, error: &dyn std::fmt::Display) -> MemoryError {
        MemoryError::Corrupt {
            path: format!("mongodb collection {}", self.collection.name()),
            reason: error.to_string(),
        }
    }

    /// The scope document's `_id`: the length makes the join unambiguous.
    fn key(&self) -> String {
        let scope = self.scope.as_str();
        format!("ev:{}:{scope}", scope.len())
    }

    /// The records of a returned scope document, parsed.
    fn records_of(&self, document: &Document) -> MemoryResult<Vec<EvidenceRecord>> {
        let Some(records) = document.get("records") else {
            return Ok(Vec::new());
        };
        let Bson::Array(records) = records else {
            return Err(self.corrupt(&"`records` is not an array"));
        };
        records
            .iter()
            .map(|entry| {
                let Bson::Document(entry) = entry else {
                    return Err(self.corrupt(&"an entry is not a document"));
                };
                let record = entry
                    .get_document("record")
                    .map_err(|error| self.corrupt(&error))?;
                from_document(record.clone()).map_err(|error| self.corrupt(&error))
            })
            .collect()
    }

    /// The pipeline of one `submit`: decide, then write (see the module's page).
    fn submit_pipeline(&self, record: &EvidenceRecord, token: &str) -> MemoryResult<Vec<Document>> {
        let limit = i64::try_from(self.settings.limits.records_per_scope).unwrap_or(i64::MAX);
        let stored = to_document(record).map_err(|error| self.corrupt(&error))?;
        let promotion = record.promotion_id.as_str();
        let l1 = record.l1_scope.as_str();
        let entry = doc! {
            "promotion_id": promotion,
            "l1_scope": l1,
            "record": stored,
        };
        let is_mine = doc! { "$and": [
            { "$eq": [ "$$this.promotion_id", { "$literal": promotion } ] },
            { "$eq": [ "$$this.l1_scope", { "$literal": l1 } ] },
        ] };
        let current = Bson::Document(doc! { "$ifNull": [ "$records", [] ] });
        let mine = doc! { "$filter": { "input": current.clone(), "cond": is_mine.clone() } };
        let others = doc! { "$filter": { "input": "$records", "cond": { "$not": [ is_mine ] } } };
        let tombstoned = doc! { "$in": [
            promotion,
            { "$ifNull": [ "$tombstones", [] ] },
        ] };
        let accepted = doc! { "$and": [
            { "$not": [ tombstoned ] },
            { "$or": [
                { "$gt": [ { "$size": mine }, 0 ] },
                { "$lt": [ { "$size": current }, limit ] },
            ] },
        ] };
        Ok(vec![
            doc! { "$set": {
                "scope": { "$literal": self.scope.as_str() },
                "records": { "$ifNull": [ "$records", [] ] },
                "tombstones": { "$ifNull": [ "$tombstones", [] ] },
                "wrote": { "$cond": [ accepted, token, { "$ifNull": [ "$wrote", Bson::Null ] } ] },
            } },
            doc! { "$set": { "records": { "$cond": [
                { "$eq": [ "$wrote", token ] },
                { "$concatArrays": [ others, [ { "$literal": entry } ] ] },
                "$records",
            ] } } },
        ])
    }
}

#[async_trait]
impl Evidence for MongoEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        self.scope.validate()?;
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        let token = uuid::Uuid::new_v4().to_string();
        let pipeline = self.submit_pipeline(&record, &token)?;
        for attempt in 1..=CREATE_ATTEMPTS {
            // Two first writers of one scope can both miss and both insert; the loser gets a
            // duplicate key and goes round again, to update.
            match self
                .collection
                .find_one_and_update(
                    doc! { "_id": self.key() },
                    UpdateModifications::Pipeline(pipeline.clone()),
                )
                .upsert(true)
                .return_document(ReturnDocument::After)
                .await
            {
                Ok(Some(document)) => {
                    // A forgotten problem is accepted and dropped (the port's rule).
                    if let Ok(forgotten) = document.get_array("tombstones")
                        && forgotten
                            .iter()
                            .any(|id| id.as_str() == Some(record.promotion_id.as_str()))
                    {
                        return Ok(record);
                    }
                    if document.get_str("wrote") != Ok(token.as_str()) {
                        return Err(MemoryError::EvidenceFull {
                            limit: self.settings.limits.records_per_scope,
                        });
                    }
                    return Ok(record);
                }
                Ok(None) => return Err(self.corrupt(&"the scope document vanished")),
                Err(error) if attempt < CREATE_ATTEMPTS && crate::is_duplicate_key(&error) => {}
                Err(error) => return Err(MemoryError::backend(error)),
            }
        }
        Err(self.corrupt(&"the scope document cannot be created"))
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        let found = self
            .collection
            .find_one(doc! { "_id": self.key() })
            .projection(doc! { "records": 1 })
            .await
            .map_err(MemoryError::backend)?;
        let mut records: Vec<EvidenceRecord> = match found {
            Some(document) => self.records_of(&document)?,
            None => Vec::new(),
        }
        .into_iter()
        .filter(|record| record.last_observed >= since)
        .collect();
        sort_evidence_freshest_first(&mut records);
        Ok(records)
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        audience.validate()?;
        let id = PromotionId::of(root_cause, audience);
        let id = id.as_str();
        // One atomic update of the scope's document: the problem's records leave the array and its
        // id joins the tombstones, which `submit`'s first stage reads. The document before the
        // update says whether there was a record to delete.
        let pipeline = vec![doc! { "$set": {
            "scope": { "$literal": self.scope.as_str() },
            "tombstones": { "$setUnion": [ { "$ifNull": [ "$tombstones", [] ] }, [ id ] ] },
            "records": { "$filter": {
                "input": { "$ifNull": [ "$records", [] ] },
                "cond": { "$ne": [ "$$this.promotion_id", { "$literal": id } ] },
            } },
        } }];
        for attempt in 1..=CREATE_ATTEMPTS {
            match self
                .collection
                .find_one_and_update(
                    doc! { "_id": self.key() },
                    UpdateModifications::Pipeline(pipeline.clone()),
                )
                .upsert(true)
                .return_document(ReturnDocument::Before)
                .await
            {
                Ok(before) => {
                    let held = before.is_some_and(|document| {
                        document.get_array("records").is_ok_and(|records| {
                            records.iter().any(|entry| {
                                entry
                                    .as_document()
                                    .is_some_and(|entry| entry.get_str("promotion_id") == Ok(id))
                            })
                        })
                    });
                    return Ok(held);
                }
                Err(error) if attempt < CREATE_ATTEMPTS && crate::is_duplicate_key(&error) => {}
                Err(error) => return Err(MemoryError::backend(error)),
            }
        }
        Err(self.corrupt(&"the scope document cannot be created"))
    }
}

impl EvidenceScopes for MongoEvidence {
    /// The same store, connection and settings, for `scope`.
    fn open(&self, scope: &MemoryScope) -> DynEvidence {
        Arc::new(Self {
            scope: scope.clone(),
            collection: self.collection.clone(),
            settings: self.settings.clone(),
        })
    }
}
