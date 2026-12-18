# Cross-process signals (3)

  rest. The candidates eligible before the cutoff are read in `(gc_after, _id)` order from the partial
  index `adam_blob_candidate` (keyed by `gc_after`, below), so a sweep costs the candidates, not the
  database. The sweep is three steps: read a page with each token, check which digests a run names,
  delete the unreferenced ones **conditional on the token it read**. A commit that names blobs
  reads which of them are stored, inserts its references, re-tokens the candidates among them and
  reads again that every blob stored at the start still is. If the sweep's delete came before the
  re-token the commit sees the blob gone, removes its references and rows, writes no run and returns
  an error of class `Conflict` (retryable): store the blob again (`blob_stored` is false) and
  retry. If it came after, the token no longer matches and the delete removes nothing. So a commit
  never names a blob a sweep took. A digest that was not stored when the commit began (never
  uploaded) is not checked. `gc_after` is when a candidate becomes eligible: the first write, or
  the last `put_blob` of the same digest, which also re-tokens it, so a blob that was just put again
  is not taken by a cutoff older than the put (`created_at` stays the first write). Each commit
