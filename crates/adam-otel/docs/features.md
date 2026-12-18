# OTel: features and versions

| Feature | Default | Adds |
|---|---|---|
| `sdk` | on, through `aws-lc` | everything but `labels`: `Settings`, `Otel`, `init`, the exporter and layer, with `reqwest`, `rustls`, `tokio` and the SDK |
| `aws-lc` | on | `sdk`, and `aws-lc-rs` as the TLS provider, for an `https` endpoint |

The workspace takes the crate with `default-features = false`:

- `adam-runtime` names nothing. It records under `labels::RunState` and links no HTTP client or TLS, which keeps
  `adam-engine`'s embedded set clean (`cargo xtask check embedded-deps`, ADR 0047).
- `adam-egress` and `adam-git-sandbox` take `sdk`: a plain `http` collector, no TLS provider.
- `adam-coder` and `adam-agent` take `aws-lc`, to export over `https`.

`tests/export.rs` needs `sdk`. Without `aws-lc` the crate adds no `-sys` package. With it, only the `aws-lc-sys` the
workspace already links.

## Versions

`opentelemetry`, `opentelemetry_sdk` and `opentelemetry-otlp` 0.33.1, `tracing-opentelemetry` 0.34.0 (*verified
2026-11-28*, local cargo registry). `opentelemetry-otlp` uses `reqwest` 0.13.1 with `default-features = false`, so the
workspace's `reqwest` is the one in the tree (*verified 2026-11-28*).
