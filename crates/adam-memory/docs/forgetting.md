# adam-memory: forgetting

`SiMemory::forget(scope, root_cause)` and `Memory::forget(audience, root_cause)` **delete** one entry. They are not retirements: nothing of its text stays in the adapter, an L2 lesson goes whatever its state, and a served lesson frees its place.

- They answer whether the entry existed (`Ok(false)` when not, so a retry lands once). Both take the stored, scrubbed root cause. A later `record` of it writes a new entry.
- L1's forget reaches [every copy](copies.md) of the scope. It leaves a tombstone with a digest, also when this copy did not hold the problem.
- `Evidence::forget(audience, root_cause)` deletes the problem's records from every L1 scope and leaves a permanent **tombstone** for its promotion id. `gather` never returns it again, and a `submit` for it is accepted and dropped, so the problem is never a candidate again.
- `forget_lesson(memory, evidence, audience, root_cause)` does both, tombstone first. A pass already judging the problem may still record the lesson once. Forget again and the tombstone holds.

A person's forget takes all of it, L1 included: [the catalog](catalog.md).

All three are **new required methods**: every implementer must add one.
