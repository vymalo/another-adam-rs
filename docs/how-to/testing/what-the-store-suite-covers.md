# Testing: what the store suite covers

Part of [testing](../testing.md).

`store_conformance!` has 49 cases. They cover:

* exact JSON round trip (unicode, `i64` bounds, floats, special keys);
* CAS conflicts, 16-way concurrent commits with one winner, journal ordering, first-writer-wins;
* non-determinism detection, due rules, agent filtering and limits, busy runs left unclaimed;
* 8 workers claiming 60 runs with no double lease, lease expiry, takeover, renew and release, pinned claims;
* one open run per conversation (16-way race), listing and counting, push configurations, purging.

`worker_leases_conformance!` adds three cases for a store that implements `release_worker_leases`. Every lease the worker holds goes, and its runs are claimable at once. Another worker's lease is untouched. A lease the owner does not hold survives the sweep. The method defaults to a no-op, so the suite is separate.

The write cost of a transcript-shaped run is **asserted**: `counting::measure_transcript_write` commits a 10 KB
message 50 times through `CountingStore`. `transcript_measurement!` emits `measure_the_transcript_write` in each
adapter, which asserts the S0 bound (under `50 × 20 KB` in all, under `20 KB` per commit). `cargo xtask dev p2-measure`
quotes the disk side; the numbers are in ADR 0055.
