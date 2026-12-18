# Using it (2)

```rust
use std::sync::Arc;

use adam_cell::OnceCell;

use adam_memory::{DynMemory, InProcessLessonStore, InProcessMemory, MemoryScope};
use adam_memory_testkit::LessonPlan;

fn store() -> &'static InProcessLessonStore {
    static STORE: OnceCell<InProcessLessonStore> = OnceCell::const_new();
    adam_cell::get_or_init(&STORE, InProcessLessonStore::new)
}

fn make(plan: &LessonPlan, scope: &MemoryScope) -> DynMemory {
    // A database adapter here would open one database whatever the scope; this reference shares a
    // store so two scopes really are two scopes on one store.
    Arc::new(InProcessMemory::shared(
        plan.settings.clone(),
        scope.clone(),
        InProcessLessonStore::clone(store()),
    ))
}

adam_memory_testkit::memory_conformance!(crate::make);
```

`$make` is a path to a `fn(&LessonPlan, &MemoryScope) -> DynMemory`. The macro calls it once per
case with the case's scope, and twice with two scopes for `two_scopes_never_see_each_other`; an
adapter whose instances share one database must build both against it.

For L2 evidence, the same shape as `memory_conformance!`:
