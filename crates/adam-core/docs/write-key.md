# The commit's write key (ADR 0094, K1)

`RunUpdate` has a public `write_key: Option<WriteKey>`, set with `.write_key(WriteKey::new(..))`.

A commit that landed whose acknowledgement was lost is retried at the old version. Without a key that is a
`Conflict` with `actual = expected + 1`, the same as another writer's commit. With a key the store compares it
with the key of the run's **last** commit: the same key at `expected + 1` is the same commit, so the store
returns the record it recorded and writes nothing. A different or absent key at that version is still a
`Conflict`. A key names one intended commit across its retries (the attempt id and commit version make a
good one); reusing it for another commit is the caller's bug. A commit without a key clears the previous one,
so only the last commit can be replayed.

**Breaking for implementers.** A `Store` that destructures `RunUpdate` must store the key with the run (a
nullable column or field) and return the recorded record when the version is `expected + 1` and the keys are
equal. A hand-built literal adds `write_key: None`, or uses `RunUpdate::new(..)`. `MemoryStore` does it. Cases:
`commit_retry_after_a_lost_acknowledgement_lands_once`, `commit_different_write_same_version_conflicts`. The
runtime does not set a key yet.
