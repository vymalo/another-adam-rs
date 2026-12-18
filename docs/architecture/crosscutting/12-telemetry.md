# Telemetry

`adam-otel` sends spans, metrics and logs over OTLP/HTTP (ADR 0075).

* **Off unless `OTEL_EXPORTER_OTLP_ENDPOINT` is set.** Without it `Otel::start` builds no exporter and no thread.
* **Never a run's failure.** The batch queue is bounded (2048 spans). A full queue drops; an export failure is a log line.
* **The labels are a closed set.** A value passes `labels::Name` (`[a-z0-9._-]`, at most 64 bytes) or the point is not recorded. Run states and token directions are enums.
* **Spans only.** Log lines do not become span events.
* **Measured.** `adam-runtime` counts runs by state. `adam-llm-agent` records `adam.tool.duration`, `adam.llm.tokens` and `adam.llm.duration`.

`adam-coder`, `adam-agent`, `adam-egress` and `adam-git-sandbox` compose the layer beside their JSON log layer.
