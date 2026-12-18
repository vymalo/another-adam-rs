# Store testkit: conformance cases

`tests/memory.rs` runs the store, blob, body and worker-lease suites against `MemoryStore` (always on). PostgreSQL and
MongoDB run the suite from their own `tests/conformance.rs`.

- `claim_skips_busy_runs`: runs named `busy` are not claimed (live or expired lease), take no slot of the limit, and
  are not leased by the call that skipped them.
- `activity_epoch_conformance!(make)` (ANR-1575): `Store::activity` answers `open_runs` as `Some` in every store (an
  empty map with no run, never unknown). It counts open runs by epoch: no `epoch` is 0, a parked run with no wake time
  counts, a finished run and another agent's run do not, a commit that keeps the epoch keeps the count.
- `push_*`: a put creates then replaces (version, state and cursor reset, `created_at` kept), needs its run, lists per
  run in id order, round-trips unusual keys, deletes idempotently. A claim takes only active, due configs of the asked
  agents, honouring limit and lease. A commit advances the version, drops the lease, fails `Conflict` on a stale or
  replaced version and `NotFound` once deleted. Configs go with their purged run.
- `transcript_measurement!(make_store)` is a measurement, not a case: under `50 × 20 KB` in all, under `20 KB` per
  commit (the S0 bound).
