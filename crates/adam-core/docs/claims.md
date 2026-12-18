# Claim scope and the run owner

`Store::claim_due(agents, worker, scope, now, ttl, limit)` takes a closed `ClaimScope`:

| Scope | Claimable runs | Owner |
|---|---|---|
| `Any` (default) | every due run without a live lease | neither read nor written |
| `Pinned` | due runs without a live lease **and** with no owner, with `worker` as owner, or whose owner's lease ran out | the claim sets `worker` as owner (an adopted run changes owner) |

A run's *owner* is scheduling data next to the lease, not part of `RunRecord`. `release_lease` and
`commit_run` leave it alone, so a released run returns only to the same worker. A lease that *ran out* is
different: the owner never gave the run back, so the next pinned claim adopts it and the new owner rebuilds
the workspace (ADR 0002). The core does not know `Placement`; the host maps `Placement::pins_runs()` to
`ClaimScope::Pinned` ([`adam-host`](../../adam-host/README.md)). The signature change is **breaking for
implementers**; the conformance cases prove one.

## Releasing a worker's leases

`Store::release_worker_leases(worker)` drops every lease `worker` holds, so a restarted process claims at once
instead of waiting for each TTL. It keeps run owners and leaves other workers' leases alone. The caller must be
the only live process using `worker` (here `WORKER_ID` is the pod name). **Defaulted to a no-op**; a store
without it waits for the TTL. Suite: `worker_leases_conformance!`.
