//! [`MongoMemory`]: the L2 [`Memory`] port over a MongoDB collection (ADR 0081 decisions 4, 5 and
//! 10), behind the `memory` feature.
//!
//! # One document per audience
//!
//! The lessons of one audience live **in one document**, keyed by the configured **scope** and the
//! audience:
//!
//! ```text
//! { _id: "aud:<scope length>:<scope><audience>", scope, audience, wrote: "<token>",
//!   lessons: [ { audience, root_cause, remedy, ..., state, created, updated, retired_at }, ... ] }
//! ```
//!
//! The scope is part of the key (and a field) so two adapters with two scopes over one database never
//! read each other's lessons, the property `memory_conformance!`'s two-scope case proves.
//!
//! The rules are [`adam_memory::prepare`]'s, the same call the reference adapter makes, so the
//! scrub, the redaction marker, the bounds and the address check cannot drift between adapters.
//!
//! # Every operation is one atomic single-document operation
//!
//! MongoDB makes a write to one document atomic, and a standalone `mongod` has no multi-document
//! transaction, so the limit lives where the writers already meet: in the document they write.
//!
//! * `record` is one `findOneAndUpdate` (upsert) with an update pipeline. Its first stage decides,
//!   from the document as it is when the write is applied, whether the lesson is accepted: the
//!   root cause already serves (an update), or the audience serves fewer than the limit. An
//!   accepted lesson replaces the one of its root cause (keeping its `created`) and the call's
//!   token is written to `wrote`; the second stage changes `lessons` only when `wrote` is this
//!   call's token. The caller reads the answer from the returned document: its token is there or
//!   the audience is full.
//! * `recall` is one `find` of the audience document, projecting `lessons` only.
//! * `retire` is one `findOneAndUpdate` with a pipeline that maps the one lesson to `retired`
//!   unless it is, and returns the document.
//! * `forget` is one `findOneAndUpdate` with a pipeline that filters the one lesson out of the
//!   array, whatever its state; the document it returns (before the update) says whether there was one.
//!
//! There is **no second collection, no grace period and no window between two calls**, so a writer
//! that stalls, or a crash between two operations, can leave nothing behind: each operation either
//! applied whole or did not.
//!
//! # The document is bounded
//!
//! A served lesson is bounded by the limit (128 by default) and refused beyond it, never evicted. A
//! **retired** lesson is kept, as the [`Memory`] port says and the other adapters do: none is ever
//! dropped (owner decision, 2026-12-03). Lessons are a few KiB each at the default bounds (the
//! field bound is 1 KiB, an anchor and a source 16 each), so a few thousand stay under the 16 MiB
//! document limit; a deployment that passes it gets MongoDB's own error, which is a `Backend`
//! error, never a silent loss.
//!
//! # Lessons of the earlier layout
//!
//! Before ADR 0094 phase E a lesson was a document of its own (and, in phase D, a slot in a second
//! collection). Those documents are **not read and not migrated**: nothing was in production (the
//! owner, 2026-11-29), and a fold on first touch would be a second write path to prove. Drop the
//! old collection, or leave the old documents: they cannot collide with an audience document (their
//! `_id` starts with a digit, the new one with `aud:`).
//!
//! [`Memory`] is an async port (ADR 0093 decision 1) and this adapter uses the driver's async API
//! directly: it owns no runtime and blocks no thread.

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    Audience, DynMemory, Lesson, LessonDraft, LessonSettings, Memory, MemoryError, MemoryResult,
    MemoryScope, MemoryScopes, prepare, sort_lessons_newest_first,
};
use async_trait::async_trait;
use mongodb::bson::{Bson, Document, doc, from_document, to_bson, to_document};
use mongodb::options::{ReturnDocument, UpdateModifications};
use mongodb::{Collection, Database};

/// The collection a deployment's lessons live in: one per database, so two scopes on one database
/// stay apart by their documents' keys.
pub const LESSONS_COLLECTION: &str = "adam_memory_lessons";

/// How many times a first write of an audience goes round after losing the race to create its
/// document (a duplicate key on the upsert).
const CREATE_ATTEMPTS: usize = 3;

/// The L2 memory over one MongoDB collection.
pub struct MongoMemory {
    collection: Collection<Document>,
    settings: LessonSettings,
    scope: MemoryScope,
}

impl MongoMemory {
    /// A memory over `database`'s `collection`, configured with `scope` and `settings`.
    ///
    /// # Errors
    ///
    /// A MongoDB error, when the collection cannot be described.
    pub fn new(
        database: &Database,
        collection: &str,
        settings: LessonSettings,
        scope: MemoryScope,
    ) -> Result<Self, mongodb::error::Error> {
        Ok(Self {
            collection: database.collection::<Document>(collection),
            settings,
            scope,
        })
    }

    /// Open a memory from a connection string, the shape a deployment's `MEMORY_URL` takes.
    ///
    /// `database` names the database; the collection is this adapter's own (`adam_memory_lessons`),
    /// because a lesson is not a run's and has no run to share a namespace with.
    ///
    /// # Errors
    ///
    /// A MongoDB error, when the client cannot be built.
    pub async fn connect(
        uri: &str,
        database: &str,
        settings: LessonSettings,
        scope: MemoryScope,
    ) -> Result<Self, mongodb::error::Error> {
        let client = mongodb::Client::with_uri_str(uri).await?;
        Self::new(
            &client.database(database),
            LESSONS_COLLECTION,
            settings,
            scope,
        )
    }

    /// The settings it was built with.
    #[must_use]
    pub fn settings(&self) -> &LessonSettings {
        &self.settings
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

    /// The audience document's `_id`: the length makes the join unambiguous, and the prefix keeps
    /// it apart from the `_id` of a lesson document of the earlier layout (which starts with a
    /// digit).
    fn audience_key(&self, audience: &Audience) -> String {
        let scope = self.scope.as_str();
        format!("aud:{}:{scope}{}", scope.len(), audience.as_str())
    }

    /// The lessons of a returned audience document, parsed.
    fn lessons_of(&self, document: &Document) -> MemoryResult<Vec<Lesson>> {
        let Some(lessons) = document.get("lessons") else {
            return Ok(Vec::new());
        };
        let Bson::Array(lessons) = lessons else {
            return Err(self.corrupt(&"`lessons` is not an array"));
        };
        lessons
            .iter()
            .map(|lesson| match lesson {
                Bson::Document(lesson) => {
                    from_document(lesson.clone()).map_err(|error| self.corrupt(&error))
                }
                _ => Err(self.corrupt(&"a lesson is not a document")),
            })
            .collect()
    }

    /// The pipeline of one `record`: decide, then write (see the module's page).
    fn record_pipeline(&self, lesson: &Lesson, token: &str) -> MemoryResult<Vec<Document>> {
        let limit = i64::try_from(self.settings.limits.lessons_per_audience).unwrap_or(i64::MAX);
        let mut stored = to_document(lesson).map_err(|error| self.corrupt(&error))?;
        let created = stored.remove("created").unwrap_or(Bson::Null);
        let root_cause = lesson.root_cause.as_str();
        let served = |input: Bson| {
            doc! { "$filter": { "input": input, "cond": { "$eq": [ "$$this.state", "active" ] } } }
        };
        let mine = |input: Bson| {
            doc! { "$filter": { "input": input, "cond": {
            "$eq": [ "$$this.root_cause", { "$literal": root_cause } ] } } }
        };
        let others = doc! { "$filter": { "input": "$lessons", "cond": {
        "$ne": [ "$$this.root_cause", { "$literal": root_cause } ] } } };
        // Stage one: is it accepted? The root cause already serves, or the audience has a place.
        let current = Bson::Document(doc! { "$ifNull": [ "$lessons", [] ] });
        let accepted = doc! { "$or": [
            { "$gt": [ { "$size": mine(Bson::Document(served(current.clone()))) }, 0 ] },
            { "$lt": [ { "$size": served(current) }, limit ] },
        ] };
        // Stage two: the lesson replaces its root cause's, keeping `created`; a retired lesson is
        // never dropped.
        let new_lesson = doc! { "$mergeObjects": [
            { "$literal": stored },
            { "created": { "$ifNull": [
                { "$arrayElemAt": [ { "$map": { "input": mine(Bson::String("$lessons".into())),
                    "in": "$$this.created" } }, 0 ] },
                { "$literal": created },
            ] } },
        ] };
        Ok(vec![
            doc! { "$set": {
                "scope": { "$literal": self.scope.as_str() },
                "audience": { "$literal": lesson.audience.as_str() },
                "lessons": { "$ifNull": [ "$lessons", [] ] },
                "wrote": { "$cond": [ accepted, token, { "$ifNull": [ "$wrote", Bson::Null ] } ] },
            } },
            doc! { "$set": { "lessons": { "$cond": [
                { "$eq": [ "$wrote", token ] },
                { "$concatArrays": [ others, [ new_lesson ] ] },
                "$lessons",
            ] } } },
        ])
    }
}

#[async_trait]
impl Memory for MongoMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        let now = Timestamp::now();
        let lesson = prepare(&self.scope, draft, &self.settings, now)?;
        let token = uuid::Uuid::new_v4().to_string();
        let pipeline = self.record_pipeline(&lesson, &token)?;
        let key = self.audience_key(&lesson.audience);
        for attempt in 1..=CREATE_ATTEMPTS {
            // Two first writers of one audience can both miss and both insert; the loser gets a
            // duplicate key and goes round again, to update.
            match self
                .collection
                .find_one_and_update(
                    doc! { "_id": &key },
                    UpdateModifications::Pipeline(pipeline.clone()),
                )
                .upsert(true)
                .return_document(ReturnDocument::After)
                .await
            {
                Ok(Some(document)) => {
                    if document.get_str("wrote") != Ok(token.as_str()) {
                        return Err(MemoryError::AudienceFull {
                            limit: self.settings.limits.lessons_per_audience,
                        });
                    }
                    return self
                        .lessons_of(&document)?
                        .into_iter()
                        .find(|stored| stored.root_cause == lesson.root_cause)
                        .ok_or_else(|| self.corrupt(&"the written lesson is missing"));
                }
                Ok(None) => return Err(self.corrupt(&"the audience document vanished")),
                Err(error) if attempt < CREATE_ATTEMPTS && crate::is_duplicate_key(&error) => {}
                Err(error) => return Err(MemoryError::backend(error)),
            }
        }
        Err(self.corrupt(&"the audience document cannot be created"))
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.scope.validate()?;
        audience.validate()?;
        let found = self
            .collection
            .find_one(doc! { "_id": self.audience_key(audience) })
            .projection(doc! { "lessons": 1 })
            .await
            .map_err(MemoryError::backend)?;
        let mut lessons: Vec<Lesson> = match found {
            Some(document) => self.lessons_of(&document)?,
            None => Vec::new(),
        }
        .into_iter()
        .filter(|lesson| lesson.state.is_served())
        .collect();
        sort_lessons_newest_first(&mut lessons);
        Ok(lessons)
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.scope.validate()?;
        audience.validate()?;
        let now = to_bson(&Timestamp::now()).map_err(|error| self.corrupt(&error))?;
        let retired = doc! { "$mergeObjects": [
            "$$this",
            { "state": "retired", "retired_at": &now, "updated": &now },
        ] };
        // A lesson already retired keeps its timestamps; the loser of two retirements reads the
        // winner's.
        let pipeline = vec![doc! { "$set": { "lessons": { "$map": {
            "input": "$lessons",
            "in": { "$cond": [
                { "$and": [
                    { "$eq": [ "$$this.root_cause", { "$literal": root_cause } ] },
                    { "$ne": [ "$$this.state", "retired" ] },
                ] },
                retired,
                "$$this",
            ] },
        } } } }];
        let written = self
            .collection
            .find_one_and_update(
                doc! {
                    "_id": self.audience_key(audience),
                    "lessons.root_cause": root_cause,
                },
                UpdateModifications::Pipeline(pipeline),
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(MemoryError::backend)?
            .ok_or_else(|| MemoryError::LessonNotFound(root_cause.to_owned()))?;
        self.lessons_of(&written)?
            .into_iter()
            .find(|lesson| lesson.root_cause == root_cause)
            .ok_or_else(|| MemoryError::LessonNotFound(root_cause.to_owned()))
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        audience.validate()?;
        // One atomic update of the audience document: the lesson leaves the array, whatever its
        // state. The filter matches only a document that holds it, so the document before the
        // update says whether there was a lesson to forget.
        let pipeline = vec![doc! { "$set": { "lessons": { "$filter": {
            "input": "$lessons",
            "cond": { "$ne": [ "$$this.root_cause", { "$literal": root_cause } ] },
        } } } }];
        let before = self
            .collection
            .find_one_and_update(
                doc! {
                    "_id": self.audience_key(audience),
                    "lessons.root_cause": root_cause,
                },
                UpdateModifications::Pipeline(pipeline),
            )
            .return_document(ReturnDocument::Before)
            .await
            .map_err(MemoryError::backend)?;
        Ok(before.is_some())
    }
}

impl MemoryScopes for MongoMemory {
    /// The same store, connection and settings, for `scope`.
    fn open(&self, scope: &MemoryScope) -> DynMemory {
        Arc::new(Self {
            scope: scope.clone(),
            collection: self.collection.clone(),
            settings: self.settings.clone(),
        })
    }
}
