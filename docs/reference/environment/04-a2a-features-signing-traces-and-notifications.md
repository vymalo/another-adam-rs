# Environment variables: optional A2A features, signing, traces and notifications

One part of the [environment variables](../environment.md) reference.


### Optional A2A features (roles that serve A2A: `all`, `control-plane`)

Nothing here is on by default but the docs; a role that does not serve A2A reads none of it. A bad value is a startup
problem (exit 78). [ADR 0030](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0030-a2a-push-notifications-list-tasks-extended-card-signatures.md),
[ADR 0031](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0031-swagger-ui-and-the-a2a-rest-binding.md), [what a client sees](../a2a-server.md).

| Variable | Meaning | Default |
|---|---|---|
| `A2A_PUSH_ALLOWED_URLS` | **turns push notifications on** and names the webhooks they may reach: comma-separated URL prefixes (`https://hooks.example.com/a2a/`) or hosts (`hooks.example.com`, `*.example.com`, `host:8443`). A client's webhook that matches none, is not `https` or is a private address is refused | unset: off, the card says `pushNotifications: false` |
| `A2A_PUSH_ALLOW_PRIVATE` | also allow webhooks on loopback, private and link-local addresses, and `http` to loopback. **Development only** | `false` |
| `A2A_PUSH_GIVE_UP_AFTER_SECS` | how long one notification may keep failing before delivery to that webhook is abandoned (1 to 604800) | `3600` |
| `A2A_PUSH_REQUEST_TIMEOUT_SECS` | how long one request to a webhook may take (1 to 120) | `15` |
| `A2A_CARD_SIGNING_KEY_FILE` | a PKCS#8 PEM private key, ECDSA P-256 or Ed25519, that signs the public and the extended card; mount it from a Secret; must exist and be usable | unset: the card is unsigned |
| `A2A_CARD_SIGNING_KEY_ID` | the signature's `kid`; needs the key file | the key's RFC 7638 thumbprint |
| `A2A_CARD_SIGNING_JKU` | the `jku` in the signature's header (where clients fetch the key set; the server serves it at `/.well-known/jwks.json`); needs the key file | unset |
| `A2A_CATALOG` | the public API catalogue at `/.well-known/api-catalog` (RFC 9727), as a JSON object (`a2a.catalog` in the file) holding `base_url`, `apis`, `catalogs` and `max_age_secs`; without it the A2A endpoint is listed at the origin of `PUBLIC_URL` | unset |
| `A2A_DOCS` | Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, both public (the calls still need a token); `false` (or `0`) turns them off | `true` |

### Model calls carry the person's signature, not adam's

adam does not sign model calls, and no variable turns signing on (the owner's decision of 2026-12-03). The person's
device signs each prompt; the agent passes that signature to the model gateway on every model call of the run, byte
for byte, as two headers beside `X-Run-Id` (which is for correlation only):

| Header | Content |
|---|---|
| `Prompt-User-Signature` | the person's COSE envelope, base64url, from the `user` member of the `prompt-statement/v1` entry of the message (at most 1,024 characters) |
| `Prompt-Binding` | the base64url CBOR preimage of the envelope's payload, from the `binding` member (at most 1,368 characters, 1 KiB decoded) |

The agent checks only their shape. The gateway recomputes the payload from the binding, checks its age and verifies the
signature. A newer message of the run brings a new pair that replaces the old one. A run with no pair sends neither
header, and the gateway refuses the call. The gateway's refusals map to a run state: `prompt_expired` parks the run
until the person's next message, `prompt_signature_invalid` and `prompt_signature_required` do not park it
([the gateway page](02-the-model-gateway.md), [the extension](../extensions.md)).

**Retired settings.** These are exit 78 on every role, from the environment or from `adam.yaml`, with a line that
names the setting: every `TURN_*` variable (`TURN_SIGNING_KEY_FILE`, `TURN_SIGNING_KEY_ID`, `TURN_VERIFY_KEYS_FILE`),
every `RUN_CERT_*` variable (`RUN_CERT_ISSUER` and the rest), and their file keys `signing.turn.*` and `run_cert.*`.
The `coder-signed` image and the `run-signer` sidecar are gone. A deployment that sets one removes it. The card's key
(`A2A_CARD_SIGNING_*`) is a different thing and stays.

## Traces (`adam-otel`)

The OTel layer of [ADR 0075](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md):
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

Metrics ride the same variable and the same switch (`adam.runs`, a counter of committed transitions labelled by the run's state; `adam.tool.duration`, a histogram of a tool call's latency labelled by the tool's registered name; `adam.llm.tokens`
and `adam.llm.duration`, a model call's tokens by direction and its latency, labelled by the alias the call was
made to; `adam.store.busy` and `adam.store.next_due_seconds`, the store's activity with no labels at all): with an
endpoint set, the process's meter exports to
`{endpoint}/v1/metrics` on a periodic reader (15 s); unset, nothing is built. A label is one of the crate's closed
sets (`adam_otel::labels`), so a metric names a run's state or a declared tool, never a person, an id or an amount.

A value the crate refuses is **one warning line and tracing stays off**, never an exit: a trace is not a reason
an agent fails. With the endpoint set, the spans the runtime writes (`adam.run`, `adam.child`) are exported; a
failed export is the SDK's own log line and never a run's failure. `adam-egress` and `adam-git-sandbox` write
events, not spans, so their log lines stay in the JSON layer.

`adam-egress` and `adam-git-sandbox` link **no TLS provider** (they take `adam-otel` with `default-features = false`),
so their exporter speaks plain `http` — an in-cluster collector. Exporting to an `https` collector from either
needs the `aws-lc` feature on its `adam-otel` dependency, which adds `reqwest`/`rustls`/`aws-lc` to a small binary.

## Cross-process notifications (`adam-notify-postgres`)

`adam-coder`, in every role (`all`, `control-plane`, `worker`): the `notify` component. Both binaries'
shared configuration parses the variable, so a bad value is exit 78 in either; `adam-agent` runs no
`notify` component, so the value has no effect there. It also has no effect on a store without a
cross-process listener: SQLite's notifier is always in-process, and MongoDB has none. Source:
`crates/adam-notify-postgres/src/lib.rs`, [the crate README](../../../crates/adam-notify-postgres/README.md).

| Variable | Meaning | Default |
|---|---|---|
| `NOTIFY_LOCAL_ONLY` | `true`/`1` or `false`/`0` (any case): keep this process's events local. `emit` delivers them to the in-process sink and does not encode, queue or `NOTIFY` them; every process's listener drops an event of its own origin anyway. Signals (wake-ups, cancels) still cross. One **process** (`ROLE=all`, one pod): with `topology: split` (a front and its workers, even one replica each) it silences the live events between them, whose state changes still reach a subscriber's 2 s fallback poll. A deployment choice, never detected. Anything else: a startup problem, exit 78 | `false` |
| `UPLOADS_INLINE_MAX_BYTES` | the largest file the agent sends inline (`uploads/v1`: a larger one asks the orchestrator for an upload slot), a whole number of bytes from 1 to 268435456 (256 MiB); set it to the orchestrator's `artifacts.maxFileBytes`. The card lists the extension with no `params`. The agent folder's `limits.max_inline_upload_bytes` wins over it; the chart value is `uploads.inlineMaxBytes`. A malformed or out-of-range value: a startup problem, exit 78. Read by every role that serves A2A | 10 MiB |
| `DEFAULT_LOCALE` | the agent's default language, one well-formed BCP 47 tag (at most 64 bytes): the card lists `locale/v1` with it ([ADR 0069](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0069-the-interface-language-is-a-hint-and-a-hint-is-all-it-is.md)). Unset: the card lists nothing. A malformed tag: a startup problem, exit 78. Read by every role that serves A2A. In the chart: `config.extraEnv` | unset |
