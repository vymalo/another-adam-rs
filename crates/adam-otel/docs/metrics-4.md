# Metrics (4)

`adam.runs` counts committed transitions, not runs: a rate or an increase means something, a value does not.
`adam.tool.duration` is recorded only when a tool answered, `adam.store.next_due_seconds` only when something
is due — a zero would read as "due now" — and `adam.store.pool.max` only when the adapter reports a ceiling. The
pool instruments are labelled by `pool`, a [`labels::StorePool`](../src/labels.rs); the in-memory store has no pool
and the MongoDB driver exposes no numbers, so only the PostgreSQL adapter is named today. The table is held to [`catalogue::EMITTED`](../src/catalogue.rs) by a test, in both directions,
so an instrument added to the code without a row here fails the build; [`tests/dashboards.rs`](../tests/dashboards.rs) holds the panels to
the same list.
