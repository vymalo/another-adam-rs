# Ports of memory and export

| Port | Defined in | Implementations | Doubles |
|---|---|---|---|
| `SiMemory` (L1) | `adam-memory` | `FolderSiMemory`, L1's only one (ADR 0081 decision 2) | `InProcessSiMemory` (reference) |
| `Memory` (L2) | `adam-memory` | `PgMemory`, `MongoMemory` (feature `memory`), `RedisMemory` (ADR 0081 M2b to M2d) | `InProcessMemory` (reference) |
| `MemoryScopes`, `EvidenceScopes` (L2 opened for one scope) | `adam-memory` | every adapter of `Memory`, and of `Evidence` | the in-process references; `scopes_cases` |
| `ScopeResolver` (whose memory a run works in) | `adam-memory` | `PersonScope`, `ConfiguredScope` | `person_scope_conformance!` |
| `MemoryCatalog` (what a person sees and deletes) | `adam-memory` | `StoreCatalog`, over `SiMemory`, `Memory` and `Evidence` | `InProcessCatalog` (reference) |
| `ProjectMembers` (who is in which project) | `adam-memory` | `NoProjects`: nobody is in any, until a host knows its members | `store_catalog_conformance!` |
| `RunSource` | `adam-export` | `RuntimeSource`: any `Store` through a `Runtime` | `source_conformance!`; `RuntimeSource` over `MemoryStore` |
| `RecordSink` | `adam-export` | `JsonLines`: any `std::io::Write` | `sink_conformance!`; `JsonLines` |

The memory testkit adds `ScopeBlindSiMemory`, `DoubleWritingSiMemory` and the same pair for L2. The suite must reject them. The export suites are in `adam-export-testkit`.
