# adam-store-sqlite

`adam_core::Store` on one SQLite file, for a test harness, a desktop or a client application that
has no database server (ADR 0053,
decisions 2 and 3; it builds ADR 0047
decision 3 in the main workspace).

## Parts

- [Where it sits, One file, one process](docs/where-it-sits.md)
- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md)
- [Concurrency](docs/concurrency.md)
- [The rules are in the database](docs/the-rules-are-in-the-database.md), [more](docs/the-rules-are-in-the-database-2.md), [more](docs/the-rules-are-in-the-database-3.md)
- [Schema and versions](docs/schema-and-versions.md), [more](docs/schema-and-versions-2.md)
- [What it does not support](docs/what-it-does-not-support.md)
- [Errors](docs/errors.md)
- [Properties against the reference model](docs/properties-against-the-reference-model.md)
- [Tests](docs/tests.md), [more](docs/tests-2.md)
- [See also, The `rusqlite` range](docs/see-also.md)
