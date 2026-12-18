# The process (3)

With `ACTIVITY_LISTEN_ADDR` set, every role also runs `activity` (in the control-plane tier on `all` and `control-plane`, in the
worker tier on `worker`): the activity route alone on its own listener ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md#get-internalactivity)).
That route also records the PostgreSQL pool as OTel gauges (`adam.store.pool.*`, [`store_pool`](../src/store_pool.rs)).

`notify` exists only for a Postgres store: SQLite's signals are in-process (`LocalNotifier`) and
MongoDB has none, so a worker polls.

A binary adds components of its own with `Agents::worker_component(name, |store, stop| async { .. })`: they
join the worker tier, so they run in `all` and `worker` and never in `control-plane`, and the host stops them
with the workers. The closure is given the store `serve` connected and the token that says "stop"; the rules
are the host's (return when the token is cancelled; one that returns early, or with an error, stops the process
with a host error). The coder's sweep of the workspaces of finished runs is one.
