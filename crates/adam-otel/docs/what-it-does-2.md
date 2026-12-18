# What it does (2)

* **Off means off.** `OTEL_EXPORTER_OTLP_ENDPOINT` unset or blank: [`Otel::start`] answers `None`
  before it builds an exporter, a provider or a thread. The test proves it by handing in a factory
  that records whether it was ever called.
* **The endpoint is checked, and no value is echoed.** A relative endpoint, a scheme other than
  `http`/`https`, a userinfo (a credential in a URL), a query or a fragment is
  [`SettingsError`], class `Invalid`. The message names the variable and the reason, never the value.
  The variable is the **base** URL: traces are posted to `{endpoint}/v1/traces`, and a base that
  already ends in `/v1/traces` is not doubled.
* **OTLP over HTTP, protobuf, no gRPC.** `opentelemetry-otlp` is resolved with
  `default-features = false, features = ["http-proto", "reqwest-client", "trace", "internal-logs"]`.
  `reqwest-client` is the async client over the **workspace's `reqwest` 0.13** (`rustls-no-provider`,
  the provider chosen by the crate's `aws-lc` feature, exactly as `adam-model-openai` does).
  `reqwest-blocking-client` is refused: it adds the blocking client (and its own thread) and pulls
  reqwest's defaults, which is the TLS trap the `tls-provider` gate exists for. `grpc-tonic` is not
  a feature of this crate's build.
