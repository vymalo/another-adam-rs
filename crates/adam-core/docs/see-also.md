# See also

**A break for implementers and for hand-built literals.** A `Store` that destructures `RunUpdate`
no longer compiles until it names `write_key`, store it with the run (the key of the last commit, a
nullable column or field), and return the recorded record when the run's version is `expected + 1`
and the keys are equal. A caller that builds a `RunUpdate { .. }` literal adds `write_key: None`, or
uses `RunUpdate::new(..)`, which sets it. `MemoryStore` does it; the testkit's
`commit_retry_after_a_lost_acknowledgement_lands_once` and
`commit_different_write_same_version_conflicts` are the cases. The runtime does not set a key yet.

## See also

[`adam-store-testkit`](../../adam-store-testkit/README.md),
[`adam-runtime`](../../adam-runtime/README.md) (the consumer of `Store`),
[`adam-error`](../../adam-error/README.md).
