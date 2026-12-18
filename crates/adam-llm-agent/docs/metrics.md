# adam-llm-agent: metrics

All instruments use `opentelemetry::global::meter`, a no-op until `adam_otel::init` finds an endpoint (ADR 0075). The tests check that each point carries exactly its declared labels.

| Instrument | Records | Labels |
|---|---|---|
| `adam.tool.duration` | one tool call's latency in seconds, only when a tool or source answered. An unresolved name makes no series | `tool` |
| `adam.llm.tokens` | tokens a model call was charged for | `direction` (`input` or `output`), `model` |
| `adam.llm.duration` | call latency in seconds; for a stream, until the last piece | `model` |

`model` is the **alias the call was made to**. The deployment configures it (`MODEL_ALIASES_FILE` or `MODEL`), so the set is closed. ADR 0075 decision 3 names `adam.model.alias_class`. No class exists in the tree, so the alias is recorded, per the ADR's 2026-11-28 amendment.

Names are checked against [`labels::Name`](../../adam-otel/src/labels.rs): `[a-z0-9._-]`, at most 64 bytes. An alias or tool name outside it records **nothing**: no instrument and no substitute label. A startup warning for such an alias is tracked in ANR-1512; it is not a refused boot.
