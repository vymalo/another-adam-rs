//! [`MongoMemory`]: the L2 [`Memory`] port over a MongoDB collection (ADR 0081 decisions 4, 5 and
//! 10), behind the `memory` feature.
//!
//! One document per lesson, keyed by the configured **scope**, the audience and the root cause:
//!
//! ```text
//! { _id, scope: "<the adapter's scope>", audience, root_cause, remedy, ..., state, created, updated }
//! ```
//!
//! The scope is the document's first key so two adapters with two scopes over one database never
//! read each other's lessons — the property `memory_conformance!`'s two-scope case proves.
//!
//! The rules are [`adam_memory::prepare`]'s, the same call the reference adapter makes, so the
//! scrub, the redaction marker, the bounds and the address check cannot drift between adapters. A
//! single document is written at a time, so a standalone `mongod` is enough (no transactions), as
//! for the run store.
//!
//! # The audience limit, without transactions
//!
//! A standalone `mongod` has no multi-document transaction, so the limit lives in **one document
//! per audience** in a second collection (`<collection>_audiences`), the one place concurrent
//! writers of an audience meet:
//!
//! ```text
//! { _id, scope, audience, seeded: true, slots: [ { rc: "<root cause>", at: <date> }, ... ] }
//! ```
//!
//! `record` is two server operations. **First** one `findOneAndUpdate` with an update pipeline on the
//! audience document: the root cause takes a slot unless it holds one, or `slots` is full (the
//! limit is the pipeline's own `$size` test, so it is decided where the writers serialize); the
//! answer says whether the slot is held. **Then** one upsert of the lesson, keyed by scope,
//! audience and root cause (a deterministic `_id` for a new document, so two writers of one root
//! cause meet in a duplicate key rather than in two documents). `retire` writes the lesson, then
//! frees the slot.
//!
//! The order is what keeps the limit: a served lesson always has its slot (the slot is taken before
//! the lesson is written and freed after it is retired), so the limit can be met early and never
//! exceeded. The crash windows and how each converges:
//!
//! * **After the slot, before the lesson** (a crash, or a failed write): the slot has no lesson. It
//!   costs a free place, nothing more. The same root cause recorded again finds its slot and writes
//!   the lesson; any other writer that meets a full audience **reconciles** first: one read of the
//!   audience's served lessons, then one pipeline update that drops the slots no served lesson backs
//!   **and that are older than the grace** ([`SLOT_GRACE`]), so a writer between its two calls keeps
//!   its slot. The one assumption: a writer does not stall longer than the grace between its two
//!   calls.
//! * **After the lesson is retired, before the slot is freed**: the slot stays held by a retired
//!   lesson. `retire` run again frees it (it frees the slot whatever it finds); a `record` of the
//!   same root cause serves it again under the slot it holds; the reconcile above drops it.
//! * **A lesson written before this layout** (no audience document): the first `record` of the
//!   audience **seeds** the slots from the lessons it serves, before any slot is taken (the claim's
//!   pipeline does nothing while `seeded` is not true), so a full audience stays full.
//!
//! [`Memory`] is an async port (ADR 0093 decision 1) and this adapter uses the driver's async API
//! directly: it owns no runtime and blocks no thread.

use adam_core::Timestamp;
use adam_memory::{
    Audience, Lesson, LessonDraft, LessonSettings, LessonState, Memory, MemoryError, MemoryResult,
    MemoryScope, prepare, sort_lessons_newest_first,
};
use async_trait::async_trait;
use futures::TryStreamExt;
use mongodb::bson::{Bson, Document, doc, from_document, to_document};
use mongodb::options::{ReturnDocument, UpdateModifications};
use mongodb::{Collection, Database};

/// The collection a deployment's lessons live in: one per database, so two scopes on one database
/// stay apart by their documents' `scope` field.
pub const LESSONS_COLLECTION: &str = "adam_memory_lessons";

/// What the audience documents' collection name adds to the lessons' collection name.
pub const AUDIENCES_SUFFIX: &str = "_audiences";

/// How old a slot without a served lesson must be before a reconcile frees it: a writer holds its
/// slot between its two calls for milliseconds, and a crashed one never comes back.
pub const SLOT_GRACE: std::time::Duration = std::time::Duration::from_secs(60);

/// The L2 memory over one MongoDB collection.
pub struct MongoMemory {
    collection: Collection<Document>,
    audiences: Collection<Document>,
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
            audiences: database.collection::<Document>(&format!("{collection}{AUDIENCES_SUFFIX}")),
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

    /// Every lesson of one audience in this scope.
    async fn load(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        let filter = doc! {
            "scope": self.scope.as_str(),
            "audience": audience.as_str(),
        };
        let mut cursor = self
            .collection
            .find(filter)
            .await
            .map_err(MemoryError::backend)?;
        let mut lessons = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(MemoryError::backend)? {
            lessons.push(self.lesson_of(document)?);
        }
        Ok(lessons)
    }

    fn lesson_of(&self, document: Document) -> MemoryResult<Lesson> {
        from_document(document).map_err(|error| self.corrupt(&error))
    }

    fn corrupt(&self, error: &dyn std::fmt::Display) -> MemoryError {
        MemoryError::Corrupt {
            path: format!("mongodb collection {}", self.collection.name()),
            reason: error.to_string(),
        }
    }

    /// The audience document's `_id`: the lengths make the join unambiguous.
    fn audience_key(&self, audience: &Audience) -> String {
        let scope = self.scope.as_str();
        format!("{}:{scope}{}", scope.len(), audience.as_str())
    }

    /// A new lesson document's `_id`.
    fn lesson_key(&self, audience: &Audience, root_cause: &str) -> String {
        let (scope, audience) = (self.scope.as_str(), audience.as_str());
        format!(
            "{}:{}:{scope}{audience}{root_cause}",
            scope.len(),
            audience.len()
        )
    }

    /// One pipeline update of the audience document, created when it is missing. Two first writers
    /// can both miss and both insert; the loser gets a duplicate key and goes round once more.
    async fn update_audience(&self, key: &str, pipeline: Vec<Document>) -> MemoryResult<Document> {
        for attempt in 0..2 {
            match self
                .audiences
                .find_one_and_update(
                    doc! { "_id": key },
                    UpdateModifications::Pipeline(pipeline.clone()),
                )
                .upsert(true)
                .return_document(ReturnDocument::After)
                .await
            {
                Ok(Some(document)) => return Ok(document),
                Ok(None) => return Err(self.corrupt(&"the audience document vanished")),
                Err(error) if attempt == 0 && crate::is_duplicate_key(&error) => {}
                Err(error) => return Err(MemoryError::backend(error)),
            }
        }
        Err(self.corrupt(&"the audience document cannot be created"))
    }

    /// Take a slot for `lesson`'s root cause, or say the audience is full. See the module's page for
    /// why a slot before the lesson keeps the limit.
    async fn claim_slot(&self, lesson: &Lesson, now: Timestamp) -> MemoryResult<()> {
        let key = self.audience_key(&lesson.audience);
        let limit = self.settings.limits.lessons_per_audience;
        let wanted = i64::try_from(limit).unwrap_or(i64::MAX);
        let slot = doc! { "rc": { "$literal": lesson.root_cause.as_str() }, "at": { "$literal": bson_date(now) } };
        let pipeline = vec![doc! { "$set": {
            "scope": { "$literal": self.scope.as_str() },
            "audience": { "$literal": lesson.audience.as_str() },
            "slots": { "$let": {
                "vars": { "cur": { "$ifNull": [ "$slots", [] ] } },
                "in": { "$cond": [
                    { "$or": [
                        { "$ne": [ "$seeded", true ] },
                        { "$in": [ { "$literal": lesson.root_cause.as_str() }, "$$cur.rc" ] },
                        { "$gte": [ { "$size": "$$cur" }, { "$literal": wanted } ] },
                    ] },
                    "$$cur",
                    { "$concatArrays": [ "$$cur", [ slot ] ] },
                ] },
            } },
        } }];
        let mut reconciled = false;
        for _ in 0..4 {
            let document = self.update_audience(&key, pipeline.clone()).await?;
            if document.get_bool("seeded") != Ok(true) {
                self.seed(&key, &lesson.audience).await?;
                continue;
            }
            let held = document
                .get_array("slots")
                .is_ok_and(|slots| slots.iter().any(|slot| slot_of(slot, &lesson.root_cause)));
            if held {
                return Ok(());
            }
            if reconciled {
                break;
            }
            reconciled = true;
            self.reconcile(&key, &lesson.audience, now).await?;
        }
        Err(MemoryError::AudienceFull { limit })
    }

    /// Fill the slots of an audience document no writer has seeded from the lessons the audience
    /// already serves (those written before this layout), once. Nothing is claimed before this.
    async fn seed(&self, key: &str, audience: &Audience) -> MemoryResult<()> {
        let served = self.served_root_causes(audience).await?;
        let slots: Vec<Bson> = served
            .into_iter()
            .map(|rc| Bson::Document(doc! { "rc": rc, "at": bson_date_millis(0) }))
            .collect();
        self.audiences
            .update_one(
                doc! { "_id": key, "seeded": { "$ne": true } },
                UpdateModifications::Pipeline(vec![doc! { "$set": {
                    "slots": { "$literal": slots },
                    "seeded": true,
                } }]),
            )
            .await
            .map_err(MemoryError::backend)?;
        Ok(())
    }

    /// Free the slots no served lesson backs and that are older than [`SLOT_GRACE`].
    async fn reconcile(&self, key: &str, audience: &Audience, now: Timestamp) -> MemoryResult<()> {
        let backed: Vec<Bson> = self
            .served_root_causes(audience)
            .await?
            .into_iter()
            .map(Bson::String)
            .collect();
        let cutoff = bson_date_millis(now.as_millisecond() - grace_millis());
        self.audiences
            .update_one(
                doc! { "_id": key },
                UpdateModifications::Pipeline(vec![doc! { "$set": { "slots": { "$filter": {
                    "input": { "$ifNull": [ "$slots", [] ] },
                    "cond": { "$or": [
                        { "$in": [ "$$this.rc", { "$literal": backed } ] },
                        { "$gt": [ "$$this.at", { "$literal": cutoff } ] },
                    ] },
                } } } }]),
            )
            .await
            .map_err(MemoryError::backend)?;
        Ok(())
    }

    async fn served_root_causes(&self, audience: &Audience) -> MemoryResult<Vec<String>> {
        let mut cursor = self
            .collection
            .find(doc! {
                "scope": self.scope.as_str(),
                "audience": audience.as_str(),
                "state": "active",
            })
            .projection(doc! { "root_cause": 1 })
            .await
            .map_err(MemoryError::backend)?;
        let mut out = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(MemoryError::backend)? {
            if let Ok(rc) = document.get_str("root_cause") {
                out.push(rc.to_owned());
            }
        }
        Ok(out)
    }

    /// Free the slot of `root_cause`, whatever state it finds.
    async fn free_slot(&self, audience: &Audience, root_cause: &str) -> MemoryResult<()> {
        self.audiences
            .update_one(
                doc! { "_id": self.audience_key(audience) },
                doc! { "$pull": { "slots": { "rc": root_cause } } },
            )
            .await
            .map_err(MemoryError::backend)?;
        Ok(())
    }
}

fn bson_date(at: Timestamp) -> Bson {
    bson_date_millis(at.as_millisecond())
}

fn bson_date_millis(millis: i64) -> Bson {
    Bson::DateTime(mongodb::bson::DateTime::from_millis(millis))
}

fn grace_millis() -> i64 {
    i64::try_from(SLOT_GRACE.as_millis()).unwrap_or(i64::MAX)
}

/// Whether one element of `slots` is `root_cause`'s.
fn slot_of(slot: &Bson, root_cause: &str) -> bool {
    slot.as_document()
        .and_then(|slot| slot.get_str("rc").ok())
        .is_some_and(|rc| rc == root_cause)
}

#[async_trait]
impl Memory for MongoMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        let now = Timestamp::now();
        let lesson = prepare(&self.scope, draft, &self.settings, now)?;
        // The slot first: a lesson served always has one.
        self.claim_slot(&lesson, now).await?;
        let mut document = to_document(&lesson).map_err(|error| self.corrupt(&error))?;
        // An upsert keeps the creation time (`created` is only set on insert), and a fresh
        // approval serves a retired lesson again (`state` and `retired_at` are set).
        let created = document.remove("created").unwrap_or(Bson::Null);
        document.insert("scope", self.scope.as_str());
        let key = self.lesson_key(&lesson.audience, &lesson.root_cause);
        for attempt in 0..2 {
            // Two first writers of one root cause can both miss and both insert (the same `_id`);
            // the loser gets a duplicate key and goes round once more, to update.
            match self
                .collection
                .find_one_and_update(
                    doc! {
                        "scope": self.scope.as_str(),
                        "audience": lesson.audience.as_str(),
                        "root_cause": lesson.root_cause.as_str(),
                    },
                    doc! {
                        "$set": document.clone(),
                        "$setOnInsert": { "_id": &key, "created": created.clone() },
                    },
                )
                .upsert(true)
                .return_document(ReturnDocument::After)
                .await
            {
                Ok(Some(stored)) => return self.lesson_of(stored),
                Ok(None) => return Err(self.corrupt(&"the lesson vanished")),
                Err(error) if attempt == 0 && crate::is_duplicate_key(&error) => {}
                Err(error) => return Err(MemoryError::backend(error)),
            }
        }
        Err(self.corrupt(&"the lesson cannot be written"))
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.scope.validate()?;
        audience.validate()?;
        let mut lessons: Vec<Lesson> = self
            .load(audience)
            .await?
            .into_iter()
            .filter(|lesson| lesson.state.is_served())
            .collect();
        sort_lessons_newest_first(&mut lessons);
        Ok(lessons)
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.scope.validate()?;
        audience.validate()?;
        let now = Timestamp::now();
        let filter = doc! {
            "scope": self.scope.as_str(),
            "audience": audience.as_str(),
            "root_cause": root_cause,
        };
        let held = self
            .collection
            .find_one(filter.clone())
            .await
            .map_err(MemoryError::backend)?
            .ok_or_else(|| MemoryError::LessonNotFound(root_cause.to_owned()))?;
        let mut lesson = self.lesson_of(held)?;
        if lesson.state != LessonState::Retired {
            lesson.state = LessonState::Retired;
            lesson.retired_at = Some(now);
            lesson.updated = now;
            let changed = to_document(&lesson).map_err(|error| self.corrupt(&error))?;
            // Only a lesson that is not retired yet is written, so two retirements cannot undo each
            // other's timestamps; the loser reads the winner's.
            let mut retired_filter = filter.clone();
            retired_filter.insert("state", doc! { "$ne": "retired" });
            let mut fields = Document::new();
            for field in ["state", "retired_at", "updated"] {
                fields.insert(field, changed.get(field).cloned().unwrap_or(Bson::Null));
            }
            let written = self
                .collection
                .find_one_and_update(retired_filter, doc! { "$set": fields })
                .return_document(ReturnDocument::After)
                .await
                .map_err(MemoryError::backend)?;
            lesson = match written {
                Some(stored) => self.lesson_of(stored)?,
                None => {
                    let stored = self
                        .collection
                        .find_one(filter)
                        .await
                        .map_err(MemoryError::backend)?
                        .ok_or_else(|| MemoryError::LessonNotFound(root_cause.to_owned()))?;
                    self.lesson_of(stored)?
                }
            };
        }
        // After the lesson is retired, whether this call retired it or an earlier one did and
        // crashed before the slot.
        self.free_slot(audience, root_cause).await?;
        Ok(lesson)
    }
}
