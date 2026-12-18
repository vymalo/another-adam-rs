# adam-otel

The **OpenTelemetry layer** of adam-rs: OTLP/HTTP spans, metrics and logs, **off unless an endpoint is set**
(ADR 0075). Built on the `opentelemetry` crates, not by hand. `adam-coder`, `adam-agent`, `adam-egress` and
`adam-git-sandbox` compose it beside their JSON log layer.

![Start with and without an endpoint](start.svg)

Every adam binary calls one function from its async `main`:

```rust,no_run
let telemetry = adam_otel::init(adam_service::logging::env_filter());
// … the process runs …
if let Some(otel) = telemetry {
    otel.shutdown(); // flush, bounded by SHUTDOWN_TIMEOUT
}
```

`init` installs the JSON `fmt()` layer and, when `OTEL_EXPORTER_OTLP_ENDPOINT` is set, the OTel layer beside it. With
no endpoint the log is what it was and nothing is built. A refused setting is one warning line and tracing stays off;
it never exits the process. A host with its own subscriber composes `Otel::start(&settings)?` and `otel.layer()`.

Both need a Tokio runtime: outside one, `Otel::start` answers `StartError::NoRuntime`. `SettingsError` is `Invalid`;
`StartError` is `Invalid`, or `Internal` for `NoRuntime`.

## Pages

[Export](docs/export.md) · [Bounds and API](docs/bounds.md) · [Metrics](docs/metrics.md) ·
[Labels and dashboards](docs/labels.md) · [Logs](docs/logs.md) · [Features and versions](docs/features.md)
