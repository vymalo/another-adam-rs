# adam-store-postgres

`adam_core::Store` on PostgreSQL 18 or later through `tokio-postgres`, pooled by `deadpool-postgres`
(ADR 0053,
decision 1: the driver changed, the schema and the statements did not), and — behind the `memory`
feature — the PostgreSQL L2 memory adapter `PgMemory` (ADR
0081,
slice M2b).

## Parts

- [Where it sits](docs/where-it-sits.md)
- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md), [more](docs/api-at-a-glance-3.md), [more](docs/api-at-a-glance-4.md), [more](docs/api-at-a-glance-5.md), [more](docs/api-at-a-glance-6.md)
- [Pool](docs/pool.md)
- [Schema version 3: the push table](docs/schema-version-3-the-push-table.md)
- [Tests: behind a transaction-mode pooler (ADR 0092)](docs/tests-behind-a-transaction-mode-pooler-a.md)
- [Tests: wire faults and kills (ADR 0095, T3b)](docs/tests-wire-faults-and-kills-adr-0095-t3b.md)
- [Tests: the memory model and races (ADR 0095, T6)](docs/tests-the-memory-model-and-races-adr-009.md)
- [See also](docs/see-also.md)
