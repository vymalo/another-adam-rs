# adam-person: tests

`cargo test -p adam-person` runs alone: the dev-dependencies turn `testkit` on. The vectors of the orchestrator's contract are in
`tests/assertion.rs`, and the minter writes them byte for byte (`our_minter_writes_the_orchestrators_bytes`).

The `testkit` feature, never on in a binary, adds:

- `StaticLeases`: one token, can be made to refuse.
- `StaticRepos`: lists what one token may do, can be stopped, counts questions.
- `StaticKeys`: keys in memory, a fetch counter, a failure switch.
- `ticket`, `ManualClock` and `Minter`.
