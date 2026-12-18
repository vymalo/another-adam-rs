# Tests: the memory model and races (ADR 0095, T6)

`tests/stronger_memory.rs` (feature `stronger`, which now also enables `memory`) plays random sequences of `MongoMemory` against the reference model of `Memory`
and starts 32 writers on two clients of four connections each (the audience limit, the last free slot, a retried record, a record against a retire, concurrent retirements,
two scopes). The model's cause pool is larger than twice the bound: the adapter keeps every retired lesson, like the others.
`cargo xtask ci stronger --only mongodb` runs it.

## See also

[`adam-store-postgres`](../../adam-store-postgres/README.md), the other adapter;
[`adam-error`](../../adam-error/README.md).
