# Where it sits

An **adapter** of the store port in [`adam-core`](../../adam-core/README.md),
checked by [`adam-store-testkit`](../../adam-store-testkit/README.md). Nothing in
`adam-core` or `adam-runtime` names it; a binary chooses it at composition
time (for example [`adam-coder`](../../../crates/adam-coder/README.md)). The `memory`
feature adds `PgMemory`, an adapter of the L2 [`Memory`](../../adam-memory/README.md) port checked by
[`adam-memory-testkit`](../../adam-memory-testkit/README.md); with the feature off the crate is the
store alone (the one table the feature needs is still in the schema, below). It also adds `PgEvidence`, an adapter of the L2
[`Evidence`](../../adam-memory/README.md) port (ADR 0093 decision 3, ADR 0096): one table, `<prefix>memory_evidence`, keyed by the
scope, the promotion id and the L1 scope's label, holding each record as one `JSONB` document; `submit` is one call of the
function `<prefix>memory_evidence_submit` (the scope's advisory lock, the bound, an upsert) and `gather` filters on
`last_observed` in Rust, to the nanosecond. `PgEvidence::migrate` creates the table and the function idempotently; they are not
