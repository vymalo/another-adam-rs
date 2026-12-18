# Usage events and metrics

## Usage events

`UsageEvent` is `#[non_exhaustive]`. An event from an older build reads each new field as `None`.

- `urgency: Option<CallUrgency>` (`asked`, `mechanism`, `note`; `with_urgency`): `None` for an interactive call, and
  left out of the JSON then.
- `usage.tools_bytes` and `tools_tokens` (an estimate): the size of the tool list the call sent
  (`ModelRequest::tools_size`). A host cannot see the tools a lean agent sends. A total keeps none.
- `response_id: Option<String>` (`with_response_id`): the provider's id of the response, when the wire stored one, so a
  client can read the call's context breakdown from the gateway.

## Metrics (ANR-1449)

One family, emitted at the commit: **`adam.runs`**, a counter of committed transitions. Its only label is `state`
(`runnable`, `parked`, `done`, `failed`), from [`adam_otel::labels::RunState`](../../adam-otel/README.md).

An exhaustive `match` maps the state, so a new store state does not compile until it has a label. The label is an
enum, never a caller's string: no run id, conversation or amount. A test asserts the attribute set is exactly `state`,
and fails when a second label appears.

Instruments come from `opentelemetry::global::meter`, a no-op where `adam_otel::init` found no endpoint (ADR 0075).
