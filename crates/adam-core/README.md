# adam-core

The seam every durable-state backend implements: the `Store` trait, the run and journal types, and an
in-memory reference store (`MemoryStore`). Also the turn key port `TurnKeys` and the turn signature (ADR 0068),
COSE and CBOR helpers that check an envelope's shape (`turn::cose_header`), and RFC 8785 canonical JSON
(`jcs`). It holds no run-certificate port: adam signs no model call (ADR 0104).

This crate is the **port**. The adapters are [`adam-store-postgres`](../adam-store-postgres/README.md) and
[`adam-store-mongodb`](../adam-store-mongodb/README.md); the shared suite
[`adam-store-testkit`](../adam-store-testkit/README.md) checks each. No database driver is a dependency.
Consumer: [`adam-runtime`](../adam-runtime/README.md). Errors: [`adam-error`](../adam-error/README.md).

| Page | Covers |
|---|---|
| [Claims and the run owner](docs/claims.md) | `ClaimScope`, `release_worker_leases` |
| [Reading runs](docs/reading-runs.md) | `list_runs`, `count_runs`, `run_header` |
| [Blobs](docs/blobs.md) | content-addressed file bytes |
| [The commit's write key](docs/write-key.md) | retry after a lost acknowledgement |

Methods added after the first release are **defaulted** where they can be, so an implementer is not
broken; each page says which are **required**.
