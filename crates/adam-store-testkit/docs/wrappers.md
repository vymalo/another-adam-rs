# Store testkit: the wrappers

- `FaultyStore` (`src/fault.rs`) fails or cuts calls: `fail_nth`, `cut_nth`. It has unit tests and a doctest.
- `CountingStore` (`src/counting.rs`) counts calls per method, reads through `load_run`, `list_runs` and `claim_due`,
  the write total and its high-water mark. A failed commit counts nothing. A forwarded header whose default read
  happens inside the adapter is not seen by the wrapper. It has a doctest.
- `src/proxy.rs` unit-tests the HTTP response parser (plain and chunked) and the toxiproxy URL's address.
