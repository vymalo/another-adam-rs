# Optional a2a features, signing, traces and notifications (9)

## Traces (`adam-otel`)

The OTel layer of ADR 0075:
OTLP/HTTP spans, **off unless an endpoint is set**. `adam-coder`, `adam-agent`, `adam-egress` and
`adam-git-sandbox` compose the layer beside their JSON log layer (ANR-1412). The chart renders both variables
from its `otel` block (`otel.endpoint`, `otel.serviceName`; ANR-1413) and renders nothing when the endpoint is
empty, so a release that never sets it is unchanged; a deployment may still set them through `config.extraEnv`
instead. Source: [`adam-otel`](../../../crates/adam-otel/README.md).

| Variable | Meaning | Default |
|---|---|---|
| `OTEL_EXPORTER_OTLP_ENDPOINT` | the OTLP/HTTP collector, an absolute `http` or `https` URL with no user, password, query or fragment; unset or blank means no exporter and no thread | unset: off |
| `OTEL_SERVICE_NAME` | `service.name` of every exported span's, metric's and log record's resource | `adam` |

Logs ride it too: the process's `tracing` events are exported to `{endpoint}/v1/logs` through an allowlist, so a
record carries its message, its severity and only the named classes (an error's class, a state, a count); a
field outside that list — a prompt, an argument, a token — never reaches it. The **message** is exempt: it is
the format string the code wrote, so a call site that formats a value into it exports that value, exactly as
the JSON log on stdout already does.
