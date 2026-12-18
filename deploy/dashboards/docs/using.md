# Using the dashboards

Nothing in `deploy/coder` reads these files: the chart has no Grafana and no `otel.*` values yet (ADR 0075 decision 7). A deployment imports them itself, with `grafana import` or a sidecar that loads a ConfigMap labelled `grafana_dashboard: "1"`. It needs first:

1. a Prometheus-compatible store receiving the process's OTLP metrics: set `OTEL_EXPORTER_OTLP_ENDPOINT` on the pod ([environment reference](../../../docs/reference/environment.md));
2. a Prometheus datasource, chosen in the `datasource` variable.

The `state` variable offers exactly the closed set the instrument reports, so no selector can ask for a state the service never emits.

Back to [dashboards](../README.md).
