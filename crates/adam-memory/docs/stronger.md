# adam-memory: the stronger suites (ADR 0095, T6)

Feature `stronger`: `tests/stronger_properties.rs` plays random sequences of `FolderSiMemory` against a reference model. `tests/stronger_races.rs` starts 32 writers on one folder. Run `cargo xtask ci stronger --only memory`.

**A folder belongs to one process.** Two `FolderSiMemory` over one directory could exceed `problems_per_scope` and lose an attempt. So `FolderSiMemory::open` takes an exclusive advisory lock on `<root>/.lock` until the memory is dropped. A second open fails with `MemoryError::Locked` (`Invalid`; binaries exit 78).
