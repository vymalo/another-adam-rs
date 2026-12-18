# See also

`tests/stronger_memory.rs` (feature `stronger`, which now also enables `memory`) plays random sequences of `PgMemory` against the reference model of
`Memory` and starts 32 writers on two handles of four connections each: the audience limit, the last free slot between a new lesson and a revival, a retried record,
a record against a retire, concurrent retirements and two scopes. `cargo xtask ci stronger --only postgres` runs it with the seed it prints.

## See also

[`adam-store-mongodb`](../../adam-store-mongodb/README.md), the other adapter;
[`adam-error`](../../adam-error/README.md).
