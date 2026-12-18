# SQLite store: stronger tests (feature `stronger`, off by default; ADR 0095)

No server needed. Variables: the [testkit README](../../adam-store-testkit/README.md).

| Slice | File | Run |
|---|---|---|
| T1 | `stronger_properties.rs`: `store_properties!`, random operations against the reference model | `cargo test -p adam-store-sqlite --features stronger --test stronger_properties` |
| T2 | `stronger_races.rs`: `store_races!`, 32 workers per case on two handles of one connection each | `cargo nextest run -p adam-store-sqlite --features stronger -E 'binary(stronger_races)'`; `ADAM_TEST_RACE_WORKERS`, `_ROUNDS` |
| T3a | `stronger_faults.rs`: `store_faults!`, a fault at every call in both modes (failed before, or after with the ack lost), state compared after each, and the property under skewed clocks | the same with `binary(stronger_faults)`; `ADAM_TEST_FAULT_SCRIPTS`, `_MAX_OPS` |
