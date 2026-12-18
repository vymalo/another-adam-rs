# Tests

Adds the dependencies `adam-error` and, with the feature, `url`.

## Tests

* `tests/memory.rs`: runs the store suite, the blob suite, the body suite and the worker-lease
  suite against `MemoryStore` (always on).
* `claim_skips_busy_runs` (both scopes): runs named as `busy` are not claimed, with a live lease or an expired one,
  take no slot of the limit, and are not leased by the call that skipped them.
* `activity_epoch_conformance!(make)` (ANR-1575): `activity_counts_open_runs_by_epoch` holds that `Store::activity` answers `open_runs` as `Some` for every store (an empty map with no run, never unknown), counting open runs by the run's epoch (a state with no `epoch` is 0, a parked run with no wake time counts, a finished run and another agent's run do not, a commit that keeps the epoch keeps the count). The macro lost its `projects` argument: no adapter may answer unknown.
* `lease_until_reports_the_lease`: nothing before a claim or for an unknown run, the end of the claim, of a renewal, still the same after a commit and after a stranger's release, nothing after the holder's release, and an expired lease reported as it was.
