# The commit's write key (2)

ADR 0094
K1. `RunUpdate` gained the public field `write_key: Option<WriteKey>`, set with `.write_key(WriteKey::new(..))`.
A commit that landed and whose acknowledgement was lost is retried at the old version; without a
key that is a `Conflict` with `actual = expected + 1`, indistinguishable from another writer's
commit. With the key the store compares it with the key of the run's **last** commit: the same key
at `expected + 1` is the same commit, and the store returns the record it recorded and writes
nothing; a different or absent key at the same version is still a `Conflict`. A key names one
intended commit, fixed across its retries (the attempt's id and the commit's version are a good
key); reusing it for a different commit is the caller's bug. A commit without a key clears the
previous one, so a replay is only ever the last commit's.
