# Usage events carry the urgency of the call

The A2A side of this (`referenceTaskIds`) is in
[`adam-a2a-runtime`](../../adam-a2a-runtime/README.md), and the decision in
ADR 0003.

## Usage events carry the urgency of the call

`UsageEvent::urgency` is `Option<CallUrgency>` (`asked`, `mechanism`, `note`; built with `UsageEvent::with_urgency`),
`None` for an interactive call, and left out of the JSON then, so a stored or notified event of an older build reads as none.
`UsageEvent::usage.tools_bytes` and `tools_tokens` (an estimate) are the size of the tool list the call sent, from `ModelRequest::tools_size`: a host cannot see the tools a lean agent sends. A total keeps none.

`UsageEvent` is `#[non_exhaustive]`: no caller breaks.

`UsageEvent::response_id` is `Option<String>` (built with `UsageEvent::with_response_id`): the provider's id of the response to
the call, when the wire stored one, so a client can read the call's context breakdown from the model gateway. `None` otherwise,
and left out of the JSON then, so an event of an older build reads as none.
