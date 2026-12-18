# Schema version 3: the push collection

*Unverified:* the "MongoDB 5.0+" floor is the oldest server CI runs against
(`conformance` job), not a documented driver guarantee. The `mongodb` driver
requirement is `3.9` (verified 2026-09-29, `Cargo.toml`).

**No pool numbers.** This adapter does not implement `adam_core::PoolStats` (ANR-1536): the
`mongodb` 3.9.1 driver keeps its connection pool private — `cmap` is a private module and its
`PoolStatus` tracks only the pool's generation, not open, idle or a ceiling — so there is nothing
honest to report. A missing series beats a confident zero.

## Schema version 3: the push collection
