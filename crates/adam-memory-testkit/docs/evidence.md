# adam-memory-testkit: evidence and availability

## Evidence

The same shape as L2, with an `async fn`:

```rust
async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    Arc::new(InProcessEvidence::shared(plan.settings.clone(), scope.clone(),
        InProcessEvidenceStore::clone(store())))
}
adam_memory_testkit::evidence_conformance!(crate::make);
```

## A store that is not always reachable

All three suites take an optional second path, a `fn() -> bool`. `false` skips every test. Build it on `adam_core::testing::test_env`, so an unset variable skips the suite and `ADAM_TEST_REQUIRE_DB=1` fails it (the CI switch).

```rust
fn available() -> bool {
    adam_core::testing::test_env("ADAM_TEST_MY_DB_URL").is_some()
}
adam_memory_testkit::memory_conformance!(crate::make, crate::available);
```

The suites assume the store holds nothing under their fixed scopes and audiences. A persistent adapter must clear those keys first, or prefix every scope the macro hands it with a per-run value.
