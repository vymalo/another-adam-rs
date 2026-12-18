# What it does

This is the foundation of ADR 0075's trace slices, and the decision's exporter clause is
amended:
the exporter is built on the `opentelemetry` crates, not by hand. `adam-coder`, `adam-agent`, `adam-egress` and
`adam-git-sandbox` compose the layer beside their JSON log layer (ANR-1412); the configuration that reaches them
through `adam-service` and the chart is ANR-1386 and ADR 0075's D1.

## What it does

```mermaid
sequenceDiagram
    participant H as host
    participant S as Settings
    participant O as Otel
    participant T as tracing
    participant X as OTLP/HTTP collector
    H->>S: from_env() (OTEL_EXPORTER_OTLP_ENDPOINT, OTEL_SERVICE_NAME)
    S-->>H: Settings
    alt no endpoint
        H->>O: start(&settings)
        O-->>H: None (no exporter, no thread)
    else endpoint set
        H->>O: start(&settings)
        O->>O: one reqwest client, one bounded batch queue on the Tokio runtime
        O-->>H: Some(Otel)
        H->>T: Registry::default().with(otel.layer()).with(fmt())
        T->>O: span adam.run { state }
        O->>X: POST /v1/traces (protobuf)
    end
```
