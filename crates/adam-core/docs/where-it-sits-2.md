# Where it sits (2)

A run's *owner* is scheduling data next to the lease, not part of `RunRecord` or the run state.
`release_lease` and `commit_run` leave it alone, so a released run comes back only to the same
worker. A lease that *ran out* is different from one that was released: the owner never gave the
run back, so the next pinned claim after the expiry adopts it and becomes its owner (the run's
workspace is not there; the new owner rebuilds it; see ADR 0002). `adam-core` does not know
about `Placement`; the host maps `Placement::pins_runs()` to `ClaimScope::Pinned`
([`adam-host`](../../adam-host/README.md)). The signature change is breaking for anyone who
implements `Store`; the conformance cases in
[`adam-store-testkit`](../../adam-store-testkit/README.md) prove an implementation.
