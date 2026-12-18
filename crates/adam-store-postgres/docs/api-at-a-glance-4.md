# API at a glance (4)

  `lease_until`, never `state`: a reader that only needs the run's own bookkeeping (a cancel watch,
  a parent check) does not pay for the largest column.
* `load_head` is the same one-statement read as `load_run` (the `served` column), never a body row
  (`Runtime::view` is one `lease_until` + one `load_head`). `body_list` reads one
  generation in order; `gc_body` collects superseded generations older than its cutoff, never the one the run's head names (schema version 14, whatever `keep` it is given). **A `Store`
  wrapper must forward `load_head`** (as it must forward `keeps_bodies`, `body_list` and
  `gc_body`): the trait default calls the wrapper's `load_run`, so a view through a wrapper that
  does not delegate silently reads the whole state and loses the head. The wrappers in
  [`adam-store-testkit`](../../adam-store-testkit/README.md) forward them.
* `commit_run` writes the head, the body rows and the blob references **in the same transaction as
  the version CAS**, in one function call (the run row is locked `FOR NO KEY UPDATE` first). It sends only
  the body rows after the length this store last saw for the run (a hint the function verifies).
* The `Store` implementation: call `migrate()` once at boot (idempotent, safe
