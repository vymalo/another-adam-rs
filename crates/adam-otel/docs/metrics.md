# OTel: metrics

`Otel::meter()` gives the meter. A periodic reader posts to `{endpoint}/v1/metrics` every `METRICS_INTERVAL` (15 s),
`EXPORT_TIMEOUT` per export. Recording never blocks a run.

`start` installs the meter provider **globally**: a crate that records uses `opentelemetry::global::meter(..)`, asked per
measurement (one cached before `init` stays the no-op). A dropped `Otel` without `shutdown()` leaves the reader running.

| Instrument | Kind | Unit | Labels | By |
|---|---|---|---|---|
| `adam.runs` | counter | | `state` | `adam-runtime` |
| `adam.tool.duration` | histogram | `s` | `tool` | `adam-llm-agent` |
| `adam.llm.tokens` | counter | | `direction`, `model` | `adam-llm-agent` |
| `adam.llm.duration` | histogram | `s` | `model` | `adam-llm-agent` |
| `adam.run_pod.cpu_guard.flags` | counter | | `rule`, `action` | `adam-env-kubernetes` |
| `adam.run_pod.cpu_guard.samples` | counter | | `result` | `adam-env-kubernetes` |
| `adam.run_pod.cpu_guard.stops` | counter | | | `adam-env-kubernetes` |
| `adam.store.busy` | gauge | | | `adam-service` |
| `adam.store.next_due_seconds` | gauge | `s` | | `adam-service` |
| `adam.store.pool.open` | gauge | | `pool` | `adam-service` |
| `adam.store.pool.idle` | gauge | | `pool` | `adam-service` |
| `adam.store.pool.max` | gauge | | `pool` | `adam-service` |

- `adam.runs` counts transitions, not runs: read a rate.
- `adam.tool.duration` only when a tool answered. `next_due_seconds` only when something is due (zero would read "due
  now"). `pool.max` only when the adapter reports a ceiling; only PostgreSQL does.
- A test holds this table to [`catalogue::EMITTED`](../src/catalogue.rs): an instrument without a row fails the build.
