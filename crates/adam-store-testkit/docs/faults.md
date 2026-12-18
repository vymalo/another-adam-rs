# Store testkit: wire faults and kills (ADR 0095, T3b; feature `stronger`)

The suites are in `adam-store-postgres` and `adam-store-mongodb` (`tests/stronger_proxy_faults.rs`,
`tests/stronger_kills.rs`). Adds `adam-error` and, with the feature, `url`.

## `proxy`

A client of a toxiproxy server's HTTP API, over a `tokio` socket with no HTTP crate.

- `Wire::{Requests, Replies { after_bytes }, Latency, Hang}` and `ProxyCut` (a `fault::Cut`).
- `route`: the proxy of one database for a test, from `ADAM_TEST_TOXIPROXY_URL`, `ADAM_TEST_<NAME>_PROXY_PORT` and
  `ADAM_TEST_<NAME>_UPSTREAM`.
- `store_proxy_faults!(make)`: seven tests per networked store. Pass `between_commands = true` for a store that writes
  a commit as several commands.
- `ADAM_TEST_PROXY_SCRIPTS` (default 2) sets the generated scripts of a wire sweep.

## `kill`

- `Container` (`docker` or `podman`, set by `ADAM_TEST_CONTAINER_CLI`).
- `acknowledged_writes_survive_a_server_kill` and `a_killed_client_leaves_the_state_before_or_after`.
- `store_kill_faults!(make, container = "ADAM_TEST_<DB>_CONTAINER")`.

`ADAM_TEST_REQUIRE_TOXIPROXY=1` turns a missing toxiproxy or container into a failure.

## `fault`

New: the `Cut` trait, `FaultyStore::cut_nth` and `Mode::Wire`. `Mode::Wire` is a **new variant** of the testkit's own
`Mode`, so a `match` over it must name it. A wire fault's `Strike` has `mode` `Before` when the cut guarantees the
request was lost, and `Wire` when the call may have landed.
