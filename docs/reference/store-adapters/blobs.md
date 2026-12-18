# Blobs

`keeps_blobs` / `blob_stored` / `put_blob` / `get_blob` / `purge_blobs` keep a file artifact's bytes **out of the run's
state**, content-addressed by `BlobId` (SHA-256, 64 lower-case hex, computed in `adam-runtime`).

- A commit names the digests it **adds** (`RunUpdate.blobs`, a delta the store unions); a commit that names none keeps the
  earlier ones.
- `purge_finished` deletes a blob once no surviving run references it and it is older than the cutoff. `purge_blobs(before)`
  is the same sweep alone.
- `blob_stored(id)` is one indexed existence check. The runtime checks it before re-sending a file's bytes, so an uploaded
  file is uploaded once.
- A store that keeps no blobs leaves the bytes in the state.

**A hand-built `RunUpdate { .. }` literal stops compiling** when it gains a field: add `blobs: Vec::new()` or use
`RunUpdate::new`.
