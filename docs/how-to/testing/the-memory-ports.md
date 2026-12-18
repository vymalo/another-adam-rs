# Testing: the memory ports

Part of [the stronger tests](the-stronger-tests.md).

`Memory`, `SiMemory` and `Evidence` have the same two suites (ADR 0095, slice T6):

* A **model** of each port, written from its contract, is played against the adapter on random sequences. A sequence meets every limit: three lessons per audience, three problems per scope, four evidence records per scope.
* A **race** per invariant starts 32 writers on two handles of one store.

The invariant that matters most: **an audience never serves more lessons than its limit**. The writers told they won are exactly the lessons served, on the in-process reference, PostgreSQL, MongoDB and Redis.

`--only memory` runs the in-process references and the in-folder L1; `--only postgres`, `--only mongodb` and
`--only redis` add their adapter's `Memory`. The testkit's own tests run the suites against adapters that check a
limit after the write, and assert they fail. One folder belongs to one process: two `FolderSiMemory` over one
directory can exceed their limits.
