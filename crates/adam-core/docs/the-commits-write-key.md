# The commit's write key

`RunUpdate` gained a public `blobs: Vec<BlobId>` field: **the ids the commit adds**, a delta the
store unions with the ids it already recorded, so a commit that names none keeps the earlier ones.
**A hand-built `RunUpdate { .. }` literal stops compiling**: add `blobs: Vec::new()` or use
`RunUpdate::new(..)` / `.blobs(..)`, which keep their meaning. `RunUpdate::new` is unchanged and
sets it empty, so every existing caller compiles.

`purge_finished` keeps its signature and extends its contract: a run's references go with it, and
the blobs no surviving run references and that were written before its `before` are deleted in the
same sweep. A digest shared by several runs survives until the last one is purged.

## The commit's write key
