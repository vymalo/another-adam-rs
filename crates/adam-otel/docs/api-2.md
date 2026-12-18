# API (2)

| Item | What |
|---|---|
| `Settings::from_env()` | reads `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_SERVICE_NAME`; a non-UTF-8 value is `NotUnicode`, a blank one is unset |
| `Settings::from_pairs(iter)` | the same from pairs, ignoring every other name (the tests use it) |
| `Settings::disabled()`, `Settings::enabled(endpoint)` | no endpoint, or one endpoint; `with_service_name(name)` |
| `Settings::endpoint()`, `service_name()`, `is_enabled()` | what was read |
| `Otel::start(&settings)` | `Ok(None)` when off; otherwise the provider, the bounded queue and the batch task, built inside the process's Tokio runtime |
| `Otel::layer()` | the layer to compose beside `tracing_subscriber::fmt()` |
| `Otel::meter()` | the meter a run's instruments are created from; its labels come from `labels` |
| `labels::RunState`, `labels::Name` | the closed label sets: a value outside a set cannot be built |
| `catalogue::EMITTED`, `catalogue::emitted(name)` | the instruments the workspace records — name, kind, unit, labels — and the list a dashboard panel is held to |
| `init(filter)` | installs the process's subscriber — JSON `fmt()` and, when an endpoint is set, the OTel layer
  beside it — and returns the running `Otel` (or `None` when off); every adam binary calls it |
