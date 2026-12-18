# Tests (3)

* `src/proxy.rs`: unit tests of the HTTP response parser (plain and chunked) and of the address of the toxiproxy URL. The wire suites are in the store crates: `tests/stronger_proxy_faults.rs` and `tests/stronger_kills.rs` of `adam-store-postgres` and `adam-store-mongodb`.
* `src/counting.rs`: unit tests of the counters (calls per method, reads through `load_run`,
  `list_runs` and `claim_due`, the write total and its high-water mark, a failed commit that
  counts nothing, a forwarded header whose default read inside the adapter the wrapper cannot
  see) and a doctest of `CountingStore`.
* `tests/memory.rs` also runs `transcript_measurement!(make_store)`; the Postgres and MongoDB
  adapters run it in `tests/conformance.rs`. It is a measurement, not a case: the test asserts the
  S0 bound (under `50 × 20 KB` in all, under `20 KB` per commit).

The Postgres and MongoDB adapters run the suite from their own
`tests/conformance.rs`.
