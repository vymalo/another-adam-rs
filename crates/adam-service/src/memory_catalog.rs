//! [`memory_catalog`]: what `memory/v1` shows of the memory this process holds (ADR 0107 slice M4).

use std::sync::Arc;

use adam_memory::{
    DynEvidenceScopes, DynMemoryCatalog, DynMemoryScopes, DynSiMemory, StatedMembers, StoreCatalog,
};

/// The stores of one agent's memory, as its process opened them.
#[derive(Clone, Default)]
pub struct MemoryStores {
    /// The L1, unless the agent keeps none.
    pub l1: Option<DynSiMemory>,
    /// Whether the deployment named an L2 (`MEMORY_URL`), reachable or not.
    pub l2_named: bool,
    /// The L2 lessons, when they could be reached.
    pub l2: Option<DynMemoryScopes>,
    /// The evidence the promotion pass files: the very store the pass was given.
    pub evidence: Option<DynEvidenceScopes>,
}

/// The catalog of `agent` over `stores`.
///
/// `None` when a part of the memory cannot be reached. A forget that left a lesson, or the evidence
/// that makes it again, would tell the person something false, so nothing is served instead.
#[must_use]
pub fn memory_catalog(agent: &str, stores: MemoryStores) -> Option<DynMemoryCatalog> {
    let catalog = StoreCatalog::new()
        .agent(agent)
        // Who calls says who is in the project, in the assertion the agent verified for that call.
        .members(Arc::new(StatedMembers))
        .open_as(adam_a2a_runtime::context_of_conversation)
        .l1(stores.l1?);
    Some(match (stores.l2_named, stores.l2, stores.evidence) {
        (false, ..) => Arc::new(catalog),
        (true, Some(lessons), Some(evidence)) => Arc::new(catalog.l2(lessons, evidence)),
        (true, ..) => return None,
    })
}

#[cfg(test)]
mod tests {
    use adam_memory::{
        EvidenceSettings, InProcessEvidence, InProcessMemory, InProcessSiMemory, LessonSettings,
        MemoryScope, Scrubber, Settings,
    };

    use super::*;

    #[test]
    fn a_memory_with_a_part_out_of_reach_is_not_served() {
        let scrub = || Scrubber::new(str::to_owned);
        let scope = || MemoryScope::new("scribe");
        let whole = MemoryStores {
            l1: Some(Arc::new(InProcessSiMemory::new(Settings::new(scrub())))),
            l2_named: true,
            l2: Some(Arc::new(InProcessMemory::new(
                LessonSettings::new(scrub()),
                scope(),
            ))),
            evidence: Some(Arc::new(InProcessEvidence::new(
                EvidenceSettings::new(scrub()),
                scope(),
            ))),
        };
        let served = |stores: MemoryStores| memory_catalog("scribe", stores).is_some();
        assert!(served(whole.clone()));
        assert!(!served(MemoryStores {
            l2: None,
            ..whole.clone()
        }));
        assert!(!served(MemoryStores {
            evidence: None,
            ..whole.clone()
        }));
        assert!(!served(MemoryStores {
            l1: None,
            ..whole.clone()
        }));
        // With no L2 named there is nothing else to reach.
        assert!(served(MemoryStores {
            l1: whole.l1,
            ..MemoryStores::default()
        }));
    }
}
