# Where it sits (3)

**Wire faults and kills (ADR 0095, T3b, feature `stronger`).** `proxy`: a client of a toxiproxy server's HTTP API (over a `tokio` socket, no
HTTP crate), `Wire::{Requests, Replies { after_bytes }, Latency, Hang}`, `ProxyCut` (a `fault::Cut`), `route` (the proxy of one database for a
test, from `ADAM_TEST_TOXIPROXY_URL`, `ADAM_TEST_<NAME>_PROXY_PORT`, `ADAM_TEST_<NAME>_UPSTREAM`) and the macro `store_proxy_faults!(make)` (seven tests
per networked store; `between_commands = true` for a store that writes a commit as several commands). `kill`: `Container` (`docker` or `podman`,
`ADAM_TEST_CONTAINER_CLI`), `acknowledged_writes_survive_a_server_kill`, `a_killed_client_leaves_the_state_before_or_after` and the macro
`store_kill_faults!(make, container = "ADAM_TEST_<DB>_CONTAINER")`. `ADAM_TEST_REQUIRE_TOXIPROXY=1` turns a missing toxiproxy or container into a
failure. `ADAM_TEST_PROXY_SCRIPTS` (default 2) sets the generated scripts of a wire sweep.
`fault`: new `Cut` trait, `FaultyStore::cut_nth` and `Mode::Wire` (a **new variant** of the testkit's own `Mode`: a `match` over it must name it);
`Strike` of a wire fault has `mode` `Before` when the cut guarantees the request was lost and `Wire` when the call may have landed.
