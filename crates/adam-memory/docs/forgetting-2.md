# Forgetting (2)

`SiMemory::forget(scope, root_cause)` and `Memory::forget(audience, root_cause)` delete one entry
and answer whether there was one (`Ok(false)` for an entry that is not there, so a retry lands
once). They are deletions, not retirements: nothing of the entry stays in the adapter, an L2 lesson is
forgotten whatever its state, and a served lesson frees its place under the limit. Both take the
stored, scrubbed root cause, as `retire` does, and reach only the scope (L1) or the configured scope
and audience (L2) they are given. A later `record` of the same root cause writes a new entry. Both
are **new required methods**: every implementer of `SiMemory` and `Memory` must add one. `Evidence::forget(audience, root_cause)` deletes the problem's records from every L1 scope and
leaves a **tombstone** for its promotion id: afterwards `gather` never returns it and a `submit` for it is
accepted and dropped, so a pass never fails over it and the problem never becomes a candidate again. It is
a new required method too. `forget_lesson(memory, evidence, audience, root_cause)` does both halves, the
tombstone first. A pass already judging the problem when the forget ran can still record the lesson once;
