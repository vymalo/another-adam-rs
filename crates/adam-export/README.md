# adam-export

Turns adam-rs runs into training records: one JSON Lines record per run, in the chat shape most
trainers read, with the facets a stack filter needs, the outcome the store holds, every string
scrubbed and every id a pseudonym. The conversion is pure: no store driver and no I/O. Where runs
come from and where records go are two ports, `RunSource` and `RecordSink`, with an adapter each
here (`RuntimeSource` over any `Store`, `JsonLines` over any `std::io::Write`) and their
conformance suites in [`adam-export-testkit`](../adam-export-testkit/README.md). The `Exporter`
reads one or several sources into one sink.

## Parts

- [What is in it](docs/what-is-in-it.md), [more](docs/what-is-in-it-2.md), [more](docs/what-is-in-it-3.md), [more](docs/what-is-in-it-4.md), [more](docs/what-is-in-it-5.md)
- [Facets](docs/facets.md), [more](docs/facets-2.md)
- [Filters](docs/filters.md)
- [Environment](docs/environment.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md).
