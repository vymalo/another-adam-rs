# OTel: export

`Settings::from_env()` reads `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_SERVICE_NAME` (`service.name`, `adam` when
unset). A blank value is unset. A non-UTF-8 one is `NotUnicode`, or unset when read through a lookup
(`from_lookup`, `init_with`: the configuration file under the environment, ADR 0099).

- **Off means off.** No endpoint: `Otel::start` answers `None` before building an exporter, provider or thread. A test
  hands in a factory that records whether it was called.
- **The endpoint is checked, never echoed.** A relative endpoint, a scheme other than `http` or `https`, userinfo, a
  query or a fragment is `SettingsError` (`Invalid`). The message names the variable, not the value. The value is the
  **base** URL: traces go to `{endpoint}/v1/traces`, and a base already ending so is not doubled.
- **OTLP over HTTP, protobuf, no gRPC.** `opentelemetry-otlp` uses `http-proto`, `reqwest-client`, `trace`,
  `internal-logs`, over the workspace's `reqwest` 0.13. `reqwest-blocking-client` is refused: it adds a thread and
  reqwest's default TLS (the trap the `tls-provider` gate exists for).
