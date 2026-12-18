# What it does (3)

* **Bounded, and never a run's failure.** One `BatchSpanProcessor` on the process's Tokio runtime
  (`runtime::Tokio`) with a queue of [`MAX_QUEUE_SIZE`] (2048) spans, batches of
  [`MAX_EXPORT_BATCH_SIZE`] (512) every [`EXPORT_INTERVAL`] (5 s). A full queue drops; an export
  failure is the SDK's `internal-logs` line through `tracing`, and nothing propagates to the caller.
  [`Otel::shutdown`] flushes for [`SHUTDOWN_TIMEOUT`] (5 s). The exporter is the **async** reqwest
  client, so [`Otel::start`] is called from an async `main`; outside a Tokio runtime it answers
  `StartError::NoRuntime` instead of panicking.
* **The closed attribute set holds.** The bridge's own attributes are off (`with_location(false)`,
  `with_tracked_inactivity(false)`, `with_threads(false)`), so a span exports the fields its
  `tracing` macro wrote. [`SpansOnly`] keeps events out, so no log line becomes a span event. The
  run span is ANR-1345's `adam.run { state }`, and the test asserts the exported attribute set is
  exactly `state`.
* **The resource names the service.** `service.name` is `OTEL_SERVICE_NAME`, `adam` when unset.
