# OTel: bounds and attributes

- **Bounded, never a run's failure.** One `BatchSpanProcessor` on the Tokio runtime: queue `MAX_QUEUE_SIZE` (2048),
  batches of `MAX_EXPORT_BATCH_SIZE` (512) every `EXPORT_INTERVAL` (5 s). A full queue drops. A failed export is an
  SDK log line. `shutdown` flushes for `SHUTDOWN_TIMEOUT` (5 s).
- **The attribute set is closed.** The bridge's own attributes are off (`with_location(false)`,
  `with_tracked_inactivity(false)`, `with_threads(false)`), and `SpansOnly` keeps log events out of spans. The run span
  is `adam.run { state }`. A test asserts the exported attributes are exactly `state`.

## API

| Item | What |
|---|---|
| `Settings::from_pairs(iter)`, `disabled()`, `enabled(endpoint)`, `with_service_name(name)` | build settings |
| `endpoint()`, `service_name()`, `is_enabled()` | read them |
| `Otel::start(&settings)` | `Ok(None)` when off |
| `Otel::layer()`, `meter()`, `shutdown()` | tracing layer, meter, flush and stop |
| `init(filter)` | the subscriber plus `Otel` |
| `catalogue::EMITTED` | the instruments the workspace records |
