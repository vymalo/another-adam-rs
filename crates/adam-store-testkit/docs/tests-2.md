# Tests (2)

* `worker_leases_*`: the sweep frees every run lease of the worker (the runs claimable at once, the owner kept), leaves another worker's lease alone, and leaves a lease the owner does not hold (the sweep keys on the holder, not the owner).
* Pinned-claim cases (`ClaimScope::Pinned`): an owned run is not given to another worker while
  it is released or after a commit, but is adopted (and the claimant becomes the owner) once the owner's lease expired; the first pinned claim sets the owner and an
  `Any` claim neither reads nor sets it; 4 workers racing on 48 runs split them exactly once and
  each gets back exactly its own.
* The `push_*` cases: a put creates then replaces (version, state and cursor reset, `created_at` kept), needs its run, lists per run in id order, round-trips configs with unusual keys, deletes idempotently; a claim takes only active, due configs of the asked agents, honours the limit and the lease, and 8 workers racing on 40 configs split them exactly once; a commit advances the version, drops the lease and fails with `Conflict` on a stale or replaced version and `NotFound` once deleted; configs go with their purged run.
* `src/fault.rs`: unit tests and a doctest of `FaultyStore` (including `fail_nth`).
