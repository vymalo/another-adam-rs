# adam-memory

The two memories of adam-rs.

- **L1**: the self-improvement memory beside the agent (problems, attempts, observations), the agent's alone. It is a folder of plain files, or the rows of the agent's own database (`RowSiMemory` over a `ShelfRows`, for an agent whose disk does not outlive it).
- **L2**, `Memory`: lessons that held across L1 scopes, shared over the network, keyed by audience within a configured scope.

- **What a person sees**, `MemoryCatalog`: the places a person has, and one list and one forget over both for one `Place` (the person, a project, or an agent with that person). `StoreCatalog` reads the real stores ([how](docs/catalog.md)), and `InProcessCatalog` is the fake a client is built against. An agent serves it with `A2A_MEMORY=true` ([`memory/v1`](../../docs/reference/memory-v1.md), a draft).

- **Whose memory a run has**, `ScopeResolver`. Two adapters:

| Adapter | L1 | L2 |
|---|---|---|
| `PersonScope`, where people are verified | one per verified person and agent, or per project. No verified person, no memory; in a project, never the person's own | the same place |
| `ConfiguredScope`, elsewhere | one per caller, which is a server and not a person | the scope the deployment configured, for everyone |

`MemoryScopes` and `EvidenceScopes` open the lessons and the evidence of any scope over one store. Every L2 adapter implements the one of its port. A run in a project may read and record, only read, or have no memory (`RunProject::memory`, `Access`), and so may one outside a project (`RunSubject::memory`); `RunScope` says which, and names the agent where several share the scope. `SiMemory::scopes` lists the L1 scopes that hold something, for the promotion pass. `PromotionPolicy::sources` says what must agree: two L1 scopes, or two chats of one memory (`Sources::Conversations`).

ADR 0081 (decisions 2 to 5, 10) and ADR 0093 (`Evidence`, promotion rule, `Reviewer`).

- [Bounds](docs/bounds.md) and [forgetting](docs/forgetting.md): what each store holds, and what deletion means.
- [Several copies of one L1](docs/copies.md): `SiMemory::changes` and `SiMemory::apply`, one forget for all of them. **Both are new required methods.**
- [Scrubbing and refusal](docs/scrubbing.md): what a text may say.
- [Tests](docs/tests.md) and [the stronger suites](docs/stronger.md).

## Errors

`MemoryError` implements `Classify`. Callers decide from the class.

| Class | Cases |
|---|---|
| `Invalid` | a refused text, bound, empty field or address; contradictory evidence; a `Locked` folder; a foreign cursor; a change no copy makes |
| `Rejected` | a full scope, problem, audience or evidence scope; too many copies; a forget the reader may not do; a run with no verified person, or in a project with no memory for it; a record by a run that may only read |
| `NotFound` | an unknown problem, attempt or lesson; a place the reader is not in |
| `Corrupt` | a file that does not parse |
| `Transient` | a storage failure (decision 12) |

Adapters map a driver failure with the public `MemoryError::backend` (`Transient`).

## Environment

None. The deployment gives the folder and scrubber.

`adam-llm-agent` depends on this crate (the `si_recall` and `si_record` tools), never the reverse. The redaction marker is a constant here, and a test in `adam-llm-agent` asserts it equals `REDACTED_MARKER`.

