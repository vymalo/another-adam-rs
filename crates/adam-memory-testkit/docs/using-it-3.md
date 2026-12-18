# Using it (3)

```rust
use std::sync::Arc;

use adam_cell::OnceCell;

use adam_memory::{DynEvidence, InProcessEvidence, InProcessEvidenceStore, MemoryScope};
use adam_memory_testkit::EvidencePlan;

fn store() -> &'static InProcessEvidenceStore {
    static STORE: OnceCell<InProcessEvidenceStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessEvidenceStore::new)
}

async fn make(plan: &EvidencePlan, scope: &MemoryScope) -> DynEvidence {
    Arc::new(InProcessEvidence::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessEvidenceStore::clone(store()),
    ))
}

adam_memory_testkit::evidence_conformance!(crate::make);
```

`$make` is an `async fn(&EvidencePlan, &MemoryScope) -> DynEvidence`, called once per case with the case's
scope and twice for `two_scopes_never_see_each_other`.

All three suites take an optional second path, to a `fn() -> bool` whose `false` skips every test
of the suite. This is the hook for a database adapter, whose store is not always reachable: build
it on `adam_core::testing::test_env`, so an unset variable skips the suite and
`ADAM_TEST_REQUIRE_DB=1` fails it instead (the CI switch).
