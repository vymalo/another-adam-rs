# MongoDB store: tests

Behind the feature `stronger`: `cargo xtask ci stronger --only faults` or `--only mongodb`.

- `tests/stronger_proxy_faults.rs`: a toxiproxy between store and database, `retryReads=false`, 3 s server selection.
  A commit is several commands (rows, references, then the head by compare-and-set), so one reply is cut at every 8
  bytes to land between them.
- `tests/stronger_kills.rs`: the server killed after acknowledged commits; a client killed mid-commit.
- `tests/stronger_memory.rs` (also enables `memory`): random `MongoMemory` sequences against the reference model, and
  32 writers on two clients of four connections (audience limit, last free slot, retried record, record against a
  retire, concurrent retirements, two scopes). The cause pool exceeds twice the bound, since the adapter keeps every
  retired lesson.

Fault and kill tests skip without `ADAM_TEST_TOXIPROXY_URL` and `ADAM_TEST_MONGODB_CONTAINER`, and fail under
`ADAM_TEST_REQUIRE_TOXIPROXY=1`.
