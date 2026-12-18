# Composing it

| `Otel::shutdown()` | flush and stop, bounded by `SHUTDOWN_TIMEOUT` |
| `SettingsError`, `StartError` | `Classify`: `SettingsError` is `Invalid`; `StartError` is `Invalid`, or `Internal` for `NoRuntime` |

## Composing it

Every adam binary calls one function, from its async `main`:

```rust,no_run
let telemetry = adam_otel::init(adam_service::logging::env_filter());
// … the process runs …
if let Some(otel) = telemetry {
    otel.shutdown();
}
```

`init` installs the process's subscriber — the JSON `fmt()` layer the binary always wrote, and the OTel
layer beside it when `OTEL_EXPORTER_OTLP_ENDPOINT` is set — and returns the running `Otel` so the caller
flushes it before exit. With no endpoint the log is exactly what it was, and nothing is built. A setting
the crate refuses is one warning line and tracing stays off; it never exits a process.

A host that wants its own subscriber composes the pieces itself:
