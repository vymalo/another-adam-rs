//! [`InProcessEvidence`]: the reference L2 evidence adapter, in the process's memory.
//!
//! It follows the same rules as a database adapter (the scope, the scrub, the marker, the bounds,
//! the address check, the upsert), so the conformance suite proves the rules, not one adapter's
//! storage.
//!
//! [`InProcessEvidenceStore`] can be shared by several adapters, so a test can put two configured
//! scopes on one store and prove they never see each other's evidence. It is a store of its own, not
//! [`InProcessLessonStore`](crate::InProcessLessonStore) with a second table: a store may implement
//! [`Evidence`] without [`Memory`](crate::Memory) (ADR 0093 decision 3), and the two hold different
//! values under different keys.

use adam_cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use adam_core::Timestamp;
use async_trait::async_trait;

use crate::evidence::{prepare_evidence, sort_evidence_freshest_first};
use crate::{
    Audience, DynEvidence, Evidence, EvidenceDraft, EvidenceRecord, EvidenceScopes,
    EvidenceSettings, MemoryError, MemoryResult, MemoryScope, PromotionId,
};

/// One memory scope's records, keyed by promotion id and L1 scope label.
type Records = BTreeMap<(PromotionId, String), EvidenceRecord>;
/// Every memory scope of the store.
type Scopes = BTreeMap<String, Records>;
/// The promotion ids a memory scope has forgotten.
type Tombstones = BTreeMap<String, BTreeSet<PromotionId>>;

/// The storage several [`InProcessEvidence`] adapters can share.
///
/// It is keyed by the adapter's configured scope first, so two adapters with two scopes over one
/// store are the in-process image of two scopes on one database.
#[derive(Clone, Default)]
pub struct InProcessEvidenceStore {
    scopes: Arc<Cell<Scopes>>,
    tombstones: Arc<Cell<Tombstones>>,
}

impl InProcessEvidenceStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// An evidence adapter in a `BTreeMap`, keyed by the configured scope, the promotion id and the L1
/// scope label.
pub struct InProcessEvidence {
    settings: EvidenceSettings,
    scope: MemoryScope,
    store: InProcessEvidenceStore,
}

impl InProcessEvidence {
    /// An empty adapter, under its own store, with `settings`' scrub and bounds.
    #[must_use]
    pub fn new(settings: EvidenceSettings, scope: MemoryScope) -> Self {
        Self::shared(settings, scope, InProcessEvidenceStore::new())
    }

    /// An empty adapter over `store`, so several scopes can share one store.
    #[must_use]
    pub fn shared(
        settings: EvidenceSettings,
        scope: MemoryScope,
        store: InProcessEvidenceStore,
    ) -> Self {
        Self {
            settings,
            scope,
            store,
        }
    }

    /// The settings it was built with.
    #[must_use]
    pub fn settings(&self) -> &EvidenceSettings {
        &self.settings
    }

    /// The scope it is configured with.
    #[must_use]
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }
}

#[async_trait]
impl Evidence for InProcessEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        self.scope.validate()?;
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        self.store.scopes.with(|scopes| {
            // A forgotten problem is accepted and dropped. Checked under the records' lock, and
            // `forget` leaves its tombstone before it takes that lock, so a submission that passed
            // this check is removed by the forget that follows it.
            if self.store.tombstones.read(|tombstones| {
                tombstones
                    .get(self.scope.as_str())
                    .is_some_and(|ids| ids.contains(&record.promotion_id))
            }) {
                return Ok(record);
            }
            let records = scopes.entry(self.scope.as_str().to_owned()).or_default();
            let key = (record.promotion_id.clone(), record.l1_scope.clone());
            if !records.contains_key(&key)
                && records.len() >= self.settings.limits.records_per_scope
            {
                return Err(MemoryError::EvidenceFull {
                    limit: self.settings.limits.records_per_scope,
                });
            }
            // The second submission replaces the first: a record is the L1 scope's current evidence.
            records.insert(key, record.clone());
            Ok(record)
        })
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        self.store.scopes.with(|scopes| {
            let mut records: Vec<EvidenceRecord> = scopes
                .get(self.scope.as_str())
                .map(|records| {
                    records
                        .values()
                        .filter(|record| record.last_observed >= since)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            sort_evidence_freshest_first(&mut records);
            Ok(records)
        })
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        audience.validate()?;
        let id = PromotionId::of(root_cause, audience);
        self.store.tombstones.with(|tombstones| {
            tombstones
                .entry(self.scope.as_str().to_owned())
                .or_default()
                .insert(id.clone());
        });
        self.store.scopes.with(|scopes| {
            let Some(records) = scopes.get_mut(self.scope.as_str()) else {
                return Ok(false);
            };
            let before = records.len();
            records.retain(|(promotion, _), _| *promotion != id);
            Ok(records.len() < before)
        })
    }
}

impl EvidenceScopes for InProcessEvidence {
    fn open(&self, scope: &MemoryScope) -> DynEvidence {
        Arc::new(Self::shared(
            self.settings.clone(),
            scope.clone(),
            self.store.clone(),
        ))
    }
}
