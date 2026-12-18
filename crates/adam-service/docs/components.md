# adam-service: components and roles

| Role | Components | Also |
|---|---|---|
| `all` (default) | `a2a-server`, `worker`, `notify` | |
| `control-plane` | `a2a-server`, `notify` | the runtime knows the agent and the `child-sessions/v1` helpers as starters only: no model, no tools |
| `worker` | `worker`, `health`, `notify` | `/healthz` on `LISTEN_ADDR` (and `GET /internal/activity`, bearer-protected, while `ACTIVITY_LISTEN_ADDR` is unset), no A2A |

With `ACTIVITY_LISTEN_ADDR` set, every role also runs `activity` (control-plane tier on `all` and `control-plane`,
worker tier on `worker`): the activity route alone on its own listener. It also records the PostgreSQL pool as OTel
gauges (`adam.store.pool.*`, [`store_pool`](../src/store_pool.rs)).

**`notify`** is the `adam-notify-postgres` listener and publisher, for a Postgres store only. SQLite's signals are
in-process (`LocalNotifier`) and MongoDB has none, so a worker polls. Live events and wake-up and cancel signals cross
processes over `LISTEN`/`NOTIFY`, so a worker takes a run another process started at once, and a control plane streams
a worker's progress. It is a latency optimisation: polling stays on. It stops after the worker.

**Own components.** A binary adds one with `Agents::worker_component(name, |store, stop| async { .. })`. It joins the
worker tier (runs in `all` and `worker`, never `control-plane`) and stops with the workers. It gets the store `serve`
connected and the token that says "stop". Return when the token is cancelled: returning early, or with an error, stops the process with a host error.
