# Large bodies

| Rule | Value |
|---|---|
| Ceiling of the compact signed wire | 64 MiB |
| A call on the signed binding | 10 MiB by default, unchanged; the caller's transport signs at most 16 MiB |
| A chunk | at most 1 MiB; the server holds one chunk while it verifies it |
| A file over the limit | `uploads/v1`: a presigned `PUT`, then a reference |

The server refuses a declared total over its limit before it reads, verifies each chunk as it arrives, and never holds a
whole unverified body. A per-replica byte budget answers `503` with `Retry-After` when spent. Today's encoder holds the
whole body in memory: a body of more than a few MiB needs a streaming encoder first.
