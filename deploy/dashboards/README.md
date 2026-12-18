# Dashboards

Grafana dashboards for the metrics `adam-otel` exports. **Generated: do not edit.** `tools/dashboards/<name>.py` writes `deploy/dashboards/<name>.json`, and CI regenerates every dashboard and fails on a difference. Edit the script. Never export a dashboard from Grafana back here: the export drops the `otelMetrics` and `otelLabels` keys the test reads.

```sh
cargo xtask ci dashboards         # every dashboard, and the assertions
python3 tools/dashboards/runs.py  # one
```

The scripts use Python's standard library only. `regenerate.sh` also fails on a `*.json` with no `<name>.py`, and when no script ran.

| Dashboard | Panels | Answers |
|---|---|---|
| `runs.json` | transitions per second by state, transitions in range, failed per second, failure share, state mix | how fast runs move between states, and how much of it is failure |

There is one dashboard because the service emits one instrument: `adam.runs`, a **counter** of committed run transitions labelled `state` (`runnable`, `parked`, `done`, `failed`). Panels read a `rate` or `increase`; none can say how many runs are parked now. A second dashboard waits for a second instrument family (ADR 0075).

- [How a panel is checked](docs/checks.md)
- [Using the dashboards](docs/using.md)
