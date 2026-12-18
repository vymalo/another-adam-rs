# Using it

The evidence suite's forget cases: `forget_deletes_the_records_and_leaves_a_tombstone`,
`forget_reaches_only_its_audience_and_frees_its_places` and `forget_never_reaches_another_scope`, with the empty-key and
empty-scope cases forgetting too; `UntombstonedEvidence` (a forget that leaves no tombstone) must fail the first. The pass
suite's `a_forgotten_lesson_is_not_promoted_again` holds both the built-in and the delegating pass to it.

## Using it

For L1:

```rust
use std::sync::Arc;

use adam_memory::{DynSiMemory, InProcessSiMemory};
use adam_memory_testkit::Plan;

fn make(plan: &Plan) -> DynSiMemory {
    // `InProcessSiMemory` here; `FolderSiMemory::open(path, plan.settings.clone())` elsewhere.
    Arc::new(InProcessSiMemory::new(plan.settings.clone()))
}

adam_memory_testkit::si_memory_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynSiMemory`. In a file under `tests/`, that is `crate::make`;
keep the function out of the generated module. The cases are synchronous: no runtime is needed.

For L2 (a `static` is a `tokio::sync::OnceCell` read with `adam_cell::get_or_init`, ADR 0101; add `adam-cell` to the test's `[dev-dependencies]`):
