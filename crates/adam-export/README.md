# adam-export

Turns runs into training records: one JSON Lines record per run, in the chat shape most trainers read. Each record has facets for stack filters and the outcome the store holds. Every string is scrubbed and every id is a pseudonym. The conversion is pure: no store driver, no I/O.

![runs flow from a RunSource through the Exporter into a RecordSink](docs/pipeline.svg)

Two ports, `RunSource` and `RecordSink`, each with an adapter here (`RuntimeSource` over any `Store`, `JsonLines` over any `Write`). Their conformance suites are in [`adam-export-testkit`](../adam-export-testkit/README.md).

- [Items](docs/items.md): the public API.
- [Facets and filters](docs/facets-and-filters.md): what a record is tagged with and which runs are kept.

Decision: ADR 0087 (slices E1, E4, E5). The `export` subcommand is in [`adam-agent`](../../bin/adam-agent/README.md) and [`adam-coder`](../adam-coder/README.md). The pipeline around it: [Export runs for training](../../docs/how-to/export-runs-for-training.md).

## Environment

The crate reads none. The binaries read `EXPORT_PSEUDONYM_KEY` for `Pseudonyms::new` ([environment](../../docs/reference/environment.md)).

The record schema, per-turn samples, privacy and the outcome contract are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md).
