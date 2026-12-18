# adam-memory-testkit: race invariants

One case per invariant, named in `stronger::*`. See [the stronger tests](stronger.md).

- **`Memory`**: exactly the bound's worth of writers win and the rest get `AudienceFull`. A revival and a new lesson share one free slot. A retried record is one lesson with one creation time. A record racing a retire leaves one whole lesson in one state. Concurrent retirements are stamped once.
- **`SiMemory`**: the problem limit per scope and attempt limit per problem hold. An attempt id is one attempt, observed once, and the first observation is the record.
- **`Evidence`**: the record limit per scope holds. A resubmission replaces whole, never a mix of two writers.
- **All three**: two scopes racing never cross, and each holds its own bound (`two_scopes_racing_never_cross`).
