# How a panel is checked

`crates/adam-otel/tests/dashboards.rs` holds every panel to `adam_otel::catalogue::EMITTED` (the instruments the workspace creates) and to the closed label sets of `adam_otel::labels`. A panel that queries a metric nobody emits, or a label the instrument lacks, fails a test instead of drawing a blank graph.

Every PromQL form of a label is read: `by`, `without`, `on`, `ignoring`, `group_left`, `group_right`, and the four matcher operators. `label_replace` and `label_join` mint labels and fail the test outright. A templating variable is held to the same catalogue: `label_values(adam_runs_total, state)` is checked for both names.

Each target carries two keys Grafana ignores:

| Key | Holds |
|---|---|
| `otelMetrics` | the OTel names the expression reads, dotted (`adam.runs`) |
| `otelLabels` | the labels it groups or matches on (`state`) |

A query spells the stored name: `adam.runs` is scraped as `adam_runs_total` (`.` becomes `_`, a counter takes `_total`; verified 2026-11-28 against OpenMetrics 1.0). The test checks the expression agrees with the name it declares.

Back to [dashboards](../README.md).
