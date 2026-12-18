# Concurrency

`Memory` is an async port (ADR 0093 decision 1), and the adapter uses the client's async API (`redis`
with `tokio-rustls-comp`) directly: it owns no runtime and blocks no thread.
