# MongoDB store: the blob sweep

`purge_blobs(before)` and the sweep in `purge_finished` read the blobs that **may be orphans**, not all (schema 6).

A blob document carries a `gc` token while it is a *candidate*: set on store, and whenever a reference goes away. The
partial index `adam_blob_candidate` (by `gc_after`) serves the read, so a sweep costs the candidates.

![A commit against a sweep](blob-sweep.svg)

The sweep reads a page with each token, finds which digests a run names, and deletes the rest **conditional on the
token it read**.

A commit that names blobs reads which are stored, inserts its references, re-tokens the candidates, and reads again
that each blob still is. A commit never names a blob a sweep took. A digest not stored at the start is not checked.

`gc_after` is the first write, or the last `put_blob` of the digest, so a blob put again survives an older cutoff.
A commit with blobs costs two reads and one write more.

**Upgrade every writer.** `migrate()` marks every blob of a version 5 database once. A version 5 binary beside a 6
does not mark what it stores, and the new sweep never reads it: a leak, never a loss.
