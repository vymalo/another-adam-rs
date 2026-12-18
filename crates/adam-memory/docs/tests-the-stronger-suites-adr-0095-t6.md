# Tests: the stronger suites (ADR 0095, T6)

Feature `stronger`: `tests/stronger_properties.rs` plays random sequences of `FolderSiMemory` against the reference model of `SiMemory`, and
`tests/stronger_races.rs` starts 32 writers on one folder (the scope limit, the attempt limit, a retried record, one observation, two scopes).
**A folder belongs to one process** (an agent is a single main process): its gate is the adapter's own, so two `FolderSiMemory` over one directory could
exceed `problems_per_scope` (9 problems against 8) and lose one writer's attempt to another's. `FolderSiMemory::open` therefore takes an exclusive advisory
lock on `<root>/.lock` and holds it until the memory is dropped; a second open, in another process or this one, fails with `MemoryError::Locked` (class
`Invalid`; the binaries exit 78). The races use one adapter. `cargo xtask ci stronger --only memory` runs them.
