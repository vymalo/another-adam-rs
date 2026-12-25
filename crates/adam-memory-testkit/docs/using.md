# adam-memory-testkit: using it

## L1

```rust
use std::sync::Arc;
use adam_memory::{DynSiMemory, InProcessSiMemory};
use adam_memory_testkit::Plan;

fn make(plan: &Plan) -> DynSiMemory {
    // or `FolderSiMemory::open(path, plan.settings.clone())`
    Arc::new(InProcessSiMemory::new(plan.settings.clone()))
}
adam_memory_testkit::si_memory_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynSiMemory`. In a file under `tests/` write `crate::make`, and keep the function out of the generated module. Each call must give a separate, empty memory: the `copy_cases` build three and let them tell each other their changes. The cases are synchronous: no runtime.

## L2

A `static` is a `tokio::sync::OnceCell` read with `adam_cell::get_or_init` (ADR 0101). Add `adam-cell` to `[dev-dependencies]`.

```rust
fn store() -> &'static InProcessLessonStore {
    static STORE: OnceCell<InProcessLessonStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessLessonStore::new)
}
fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    Arc::new(InProcessMemory::shared(plan.settings.clone(), scope.clone(),
        InProcessLessonStore::clone(store())))
}
adam_memory_testkit::memory_conformance!(crate::make);
```

`$make` is a `fn(&LessonPlan, &MemoryScope) -> DynMemory`, called once per case, and twice with two scopes for `two_scopes_never_see_each_other`. An adapter whose instances share one database must build both against it.
