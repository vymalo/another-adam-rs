# Tests

`cargo test -p adam-person --features testkit`. The vectors of the orchestrator's contract are in `tests/assertion.rs`,
and the minter of the `testkit` feature writes them byte for byte (`our_minter_writes_the_orchestrators_bytes`).

The `testkit` feature adds `StaticLeases` (a lease source with one token that can be made to refuse), `StaticRepos` (a code host that lists what one token may do, can be stopped and counts its questions) and `ticket`. It also adds three helpers for the tests of a crate that builds on this one. `StaticKeys` is a key source with keys in
memory, a fetch counter and a switch that makes it fail. `ManualClock` and `Minter` complete it. It is never on in a binary.
