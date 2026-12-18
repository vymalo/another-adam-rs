# Store adapters

The `Store` port ([`adam-core`](../../crates/adam-core/README.md)) is the durable state. It holds runs, journal, leases, A2A push configs and their delivery progress. It also holds a run's file bytes (blobs), its transcript (body) and the listing of a caller's runs.
Every adapter passes the same conformance suite ([`adam-store-testkit`](../../crates/adam-store-testkit/README.md)). The PostgreSQL one runs on `tokio-postgres` pooled by `deadpool-postgres`, with `rustls` on `aws-lc-rs`. `sqlx` left with ADR 0053 decision 1; schema and statements did not change. The model: [Architecture](../architecture/01-introduction-and-goals.md#the-mental-model).
Schema: [Data: the run store](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#data-the-run-store).

- [Using a store](store-adapters/using.md)
- [What a read returns: head, state and `run_header`](store-adapters/reads.md)
- [Connecting PostgreSQL](store-adapters/connect.md)
- [Blobs](store-adapters/blobs.md)
- [Bodies and heads](store-adapters/bodies.md), [the head read](store-adapters/head-read.md)
- [The write key and deterministic ids](store-adapters/write-key.md)

Other sections (how each adapter keeps the contract, SQLite, data caveats, adding a backend) are in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md).
