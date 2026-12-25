# adam-memory: tests

`cargo test -p adam-memory` runs [`si_memory_conformance!`](../../adam-memory-testkit/README.md) against `InProcessSiMemory` and `FolderSiMemory`, plus the folder's own cases:

- a restart on the same folder reads what was written, and a fresh folder reads nothing;
- the folder holds plain JSON files;
- a second open of one folder is refused (`MemoryError::Locked`) until the first is dropped;
- two scopes share a folder and stay apart;
- a corrupt file is reported, not served, and hides no other scope. It stops only what needs it, and a corrupt tombstone stops the scope;
- two folders converge over an in-memory link, a forget on one reaches the other, and both hold after a restart;
- a folder from before the copies is read and told, and a forgotten file that outlived a crash is never served.

Other suites, each over one shared in-process store so two scopes are two scopes on one store:

| Command | Suite |
|---|---|
| `--test lesson` | `memory_conformance!` on `InProcessMemory`. PostgreSQL runs the same suite in [`adam-store-postgres`](../../adam-store-postgres/README.md) (`tests/memory.rs`, feature `memory`) |
| `--test evidence` | `evidence_conformance!` |
| `--test promotion --test promotion_wrapped` | `promotion_conformance!`, directly and through a `Rule` |
| `--test reviewer` | `reviewer_conformance!` |
| `--test catalog` | `catalog_conformance!` on `InProcessCatalog`, and a catalog that mixes people, which it must reject |
| `--test catalog_store` | `store_catalog_conformance!` on `StoreCatalog`, over the in-process stores and over a folder: the same suite, and a forget that leaves no part of a lesson. PostgreSQL, MongoDB and Redis run it as their `--test catalog` |
| `--test resolver` | `person_scope_conformance!` on `PersonScope`, and `ConfiguredScope`, which it must reject |
| `--test scopes` | `scopes_cases` on both in-process stores, and an opener that ignores the scope, which it must reject. The database adapters run the same cases |
| `--test pass` | `promotion_pass_conformance!` on `BuiltinPass` |

The unit tests cover the class table, promotion id, marker, address detector, slug and digest. They also check the Wilson bound at z = 1.96: 5 of 5 is 0.5655, 10 of 10 is 0.7225, 8 of 10 is 0.4902.

Property and race suites: [the stronger suites](stronger.md).
