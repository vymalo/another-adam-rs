# File bytes (blobs)

A file artifact's bytes are content-addressed: `adam_runtime::blob_id(&bytes)` is their SHA-256 as a
`BlobId`. The runtime uploads them before the commit that names them, so they survive later commits and are
collected once no run references them. This crate has no hash dependency and never computes a digest.

Four **defaulted** `Store` methods:

| Method | What |
|---|---|
| `keeps_blobs()` | whether file bytes stay out of a run's state (default `false`: they live in the state) |
| `blob_stored(id)` | whether `id` is there (default `false`); the runtime checks it before re-sending |
| `put_blob(id, bytes)` | store `bytes` under `id`; idempotent. A store that keeps none: `InvalidInput` |
| `get_blob(id)` | the bytes, or `None` (never written, or collected) |
| `purge_blobs(before)` | delete blobs written before `before` that no run references; returns the count |

`RunUpdate` has a public `blobs: Vec<BlobId>`: the ids a commit **adds**, unioned with those recorded. A
hand-built `RunUpdate { .. }` literal needs `blobs: Vec::new()`; `RunUpdate::new(..)` and `.blobs(..)` keep
their meaning. `purge_finished` also deletes blobs no surviving run references and written before its `before`;
a digest shared by several runs lives until the last is purged.
