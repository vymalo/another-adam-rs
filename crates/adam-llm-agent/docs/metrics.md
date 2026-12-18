# Metrics

- **`adam.tool.duration`**: histogram of one tool call's latency in seconds. Only label: `tool`, the name the model called. It is measured only when a tool or source answered, so an unresolved name creates no series. A name outside [`adam_otel::labels::Name`](../../adam-otel/README.md)'s alphabet is not measured.
- **`adam.llm.tokens`**: tokens a call was charged, by `direction` (`input` or `output`) and `model`.
- **`adam.llm.duration`**: call latency in seconds, by `model`. For a streamed turn, the time until the last piece was emitted.

`model` is the alias the call was made to, one the deployment configured (`MODEL_ALIASES_FILE` or `MODEL`), so the set is closed. ADR 0075 decision 3 names `adam.model.alias_class`; nothing defines a class, so the alias is recorded (the ADR's 2026-11-28 amendment).

An alias outside `[a-z0-9._-]` or over 64 bytes (upper case, a `/`) records nothing: no instrument, no substitute label. Startup warns about it; boot is not refused.

The instruments use `opentelemetry::global::meter`, a no-op when `adam_otel::init` found no endpoint (ADR 0075). Tests assert each point carries exactly its declared labels and that a refused name produces no point.
