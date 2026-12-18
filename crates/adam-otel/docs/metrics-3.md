# Metrics (3)

| Instrument | Kind | Unit | Labels | Recorded by |
|---|---|---|---|---|
| `adam.runs` | counter | — | `state` | `adam-runtime` |
| `adam.tool.duration` | histogram | `s` | `tool` | `adam-llm-agent` |
| `adam.llm.tokens` | counter | — | `direction`, `model` | `adam-llm-agent` |
| `adam.llm.duration` | histogram | `s` | `model` | `adam-llm-agent` |
| `adam.run_pod.cpu_guard.flags` | counter | — | `rule`, `action` | `adam-env-kubernetes` |
| `adam.run_pod.cpu_guard.samples` | counter | — | `result` | `adam-env-kubernetes` |
| `adam.run_pod.cpu_guard.stops` | counter | — | none | `adam-env-kubernetes` |
| `adam.store.busy` | gauge | — | none | `adam-service` |
| `adam.store.next_due_seconds` | gauge | `s` | none | `adam-service` |
| `adam.store.pool.open` | gauge | — | `pool` | `adam-service` |
| `adam.store.pool.idle` | gauge | — | `pool` | `adam-service` |
| `adam.store.pool.max` | gauge | — | `pool` | `adam-service` |
