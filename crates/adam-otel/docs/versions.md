# Versions

`opentelemetry` 0.33.1, `opentelemetry_sdk` 0.33.1, `opentelemetry-otlp` 0.33.1 and
`tracing-opentelemetry` 0.34.0 (*verified 2026-11-28* in the local cargo registry and against the
versions the card measured on 2026-11-27). `opentelemetry-otlp` depends on `reqwest` 0.13.1 with
`default-features = false`, so the workspace's `reqwest` is the one in the tree (*verified
2026-11-28* in its normalized `Cargo.toml`). The crate adds no `-sys` package beyond the
`aws-lc-sys` the workspace already links through `rustls`, and none at all without `aws-lc`.

## Features

| Feature | Default | What it adds |
|---|---|---|
| `sdk` | on (through `aws-lc`) | everything but `labels`: `Settings`, `Otel`, `init`, the OTLP/HTTP exporter and the tracing layer, with `reqwest`, `rustls`, `tokio` and the OpenTelemetry SDK |
| `aws-lc` | on | `sdk`, and `aws-lc-rs` as the TLS provider of `reqwest` and `rustls`, for an `https` endpoint |

The workspace takes the crate with `default-features = false`, so each member names what it needs:
