# Metrics

```rust,no_run
use tracing_subscriber::layer::SubscriberExt;

let settings = adam_otel::Settings::from_env()?;
if let Some(otel) = adam_otel::Otel::start(&settings)? {
    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer())
        .with(otel.layer());
    let _ = tracing::subscriber::set_global_default(subscriber);
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

Both run inside the process's async `main` (Tokio): `Otel::start` builds a task on that runtime and
answers `StartError::NoRuntime` elsewhere.

## Metrics
