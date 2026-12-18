# adam-core

The seam every durable-state backend implements: the `Store` trait, the run
and journal types, and an in-memory reference store. Also the turn key port
`TurnKeys` and the turn signature of ADR 0068
(slice T1), the COSE and CBOR helpers that check an envelope's shape (`turn::cose_header`), and RFC 8785
canonical JSON (`jcs`). It holds no run-certificate port: adam signs no model call (ADR 0104).

## Parts

- [Where it sits, Claim scope and the run owner](docs/where-it-sits.md), [more](docs/where-it-sits-2.md)
- [Listing runs](docs/listing-runs.md)
- [Reading a header](docs/reading-a-header.md), [more](docs/reading-a-header-2.md)
- [File bytes](docs/file-bytes.md)
- [The commit's write key](docs/the-commits-write-key.md), [more](docs/the-commits-write-key-2.md)
- [See also](docs/see-also.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md).
