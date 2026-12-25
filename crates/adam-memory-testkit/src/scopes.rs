//! The conformance cases of [`MemoryScopes`](adam_memory::MemoryScopes) and
//! [`EvidenceScopes`](adam_memory::EvidenceScopes): what is opened for one scope is that scope's.

/// The cases, as plain functions: each adapter calls the one of its port in a test of its own.
pub mod scopes_cases {
    use adam_core::{RunId, Timestamp};
    use adam_memory::{DynEvidenceScopes, DynMemoryScopes, MemoryScope, Reader, Scope};

    use crate::{Place, audience, evidence_draft, lesson_draft};

    const ROOT: &str = "the lockfile is stale";

    /// The L2 scopes of two people nobody wrote for yet: a database keeps what an earlier run left.
    fn two_people() -> [MemoryScope; 2] {
        let run = RunId::new();
        ["ada", "ben"].map(|person| {
            Scope::of(&Reader::new(format!("{person}-{run}")), &Place::Person)
                .memory_scope()
                .expect("a person has an L2 scope")
        })
    }

    /// Lessons of two scopes opened from one store are apart, and one scope opened twice is one.
    ///
    /// # Panics
    ///
    /// When a lesson crosses, or is not there when its scope is opened again.
    pub async fn lessons_opened_from_one_store_are_apart(scopes: DynMemoryScopes) {
        let [ada, ben] = two_people();
        let audience = audience("scopes");
        let hers = scopes.open(&ada);
        let his = scopes.open(&ben);
        hers.record(lesson_draft(&audience, ROOT))
            .await
            .expect("the lesson is stored");
        assert!(
            his.recall(&audience).await.expect("readable").is_empty(),
            "a lesson of another scope was served"
        );
        assert!(
            !his.forget(&audience, ROOT).await.expect("a forget"),
            "a lesson of another scope was forgotten"
        );
        let again = scopes.open(&ada).recall(&audience).await.expect("readable");
        assert_eq!(again.len(), 1, "the scope opened again holds its lesson");
    }

    /// Evidence of two scopes opened from one store is apart, its tombstones too.
    ///
    /// # Panics
    ///
    /// When a record or a tombstone crosses, or a record is not there when its scope is opened again.
    pub async fn evidence_opened_from_one_store_is_apart(scopes: DynEvidenceScopes) {
        let [ada, ben] = two_people();
        let audience = audience("scopes");
        let since = Timestamp::UNIX_EPOCH;
        let hers = scopes.open(&ada);
        let his = scopes.open(&ben);
        hers.submit(evidence_draft(&audience, "l1", ROOT))
            .await
            .expect("the evidence is stored");
        assert!(
            his.gather(since).await.expect("readable").is_empty(),
            "evidence of another scope was read"
        );
        his.forget(&audience, ROOT).await.expect("a forget");
        hers.submit(evidence_draft(&audience, "l1", ROOT))
            .await
            .expect("the evidence is stored");
        let again = scopes.open(&ada).gather(since).await.expect("readable");
        assert_eq!(again.len(), 1, "the scope opened again holds its evidence");
    }
}
