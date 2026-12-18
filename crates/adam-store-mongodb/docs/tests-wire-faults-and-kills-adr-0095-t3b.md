# Tests: wire faults and kills (ADR 0095, T3b)

Precedence: the adapter never weakens what the URI asks. `w` and `wtimeoutMS` are kept as given, and `j` is only ever
raised (`journal=false` in a URI is overridden, because it would break the contract). A `Database` handle you pass to
`MongoStore::new` is read the same way. The cost is a journal flush per acknowledged write; on a local MongoDB 8.0 the
conformance, property, race and fault suites took about 15 to 50 percent longer (noisy, same machine).

## Tests: wire faults and kills (ADR 0095, T3b)

`tests/stronger_proxy_faults.rs` (a toxiproxy between the store and the database; the proxied client runs with `retryReads=false` and a 3 s server selection, so a
cut read fails at once) and `tests/stronger_kills.rs` (the server killed after acknowledged commits, a client process killed mid-commit), behind the feature
`stronger`. A commit is several commands (the rows, the references, then the head by compare-and-set), so the reply of one commit is cut at every 8 bytes to land
between them. They skip without `ADAM_TEST_TOXIPROXY_URL` and `ADAM_TEST_MONGODB_CONTAINER` (and fail under `ADAM_TEST_REQUIRE_TOXIPROXY=1`); `cargo xtask ci stronger
--only faults` runs them.
