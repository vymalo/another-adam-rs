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
| `A2A_BINDINGS` | the A2A bindings this agent serves, a comma-separated list of `signed` (its own API: CrateStack procedures on `/rpc`, on the compact signed wire, checked against the identity provider's records, so it needs `VERIFY_REDIS_URL` and `VERIFY_IDP_KEY`) and `standard` (the standard A2A bindings for callers that are not ours: JSON-RPC at `POST /` and HTTP+JSON, behind `A2A_BEARER_TOKENS`). Either, both or none, each independent of the other; the card lists exactly the interfaces served. The aliases of earlier drafts are served in no case. Replaces `A2A_STANDARD` (ADR 0108, amended 2026-12-06), which is refused | empty: none |
| `A2A_DOCS` | Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, both public (the calls still need a token); they document the standard bindings, so `true` needs `A2A_BINDINGS=standard` (exit 78 without) | `false` |
| `A2A_SCHEDULES` | lists the `schedules/v1` extension and lets a caller create, list and delete schedules of their own; each firing is a task of that caller's ([the extension](../extensions.md)) | `false` |
| `A2A_SCHEDULES_MAX_PER_CALLER` | the most open schedules one caller may have (1 to 1000) | `20` |
| `A2A_SCHEDULES_MIN_INTERVAL_SECS` | the shortest gap between two firings of a caller's `cron`, and the shortest `after` (1 to 86400) | `60` |
| `A2A_SCHEDULES_MAX_PROMPT_BYTES` | the most bytes of a caller's schedule prompt (1 to 1048576) | `16384` |

### Who the person is (`identity/v1`, roles that serve A2A)

Off by default. With the mode on, each message carries a short-lived signed assertion of who the person is. The agent checks it against the orchestrator's published keys before anything is written. The facts, not the assertion, reach the run. A bad value is a startup problem (exit 78) that names the variable. [The extension and what the agent does with it](../extensions.md#the-identity-entry).

| Variable | Meaning | Default |
|---|---|---|
| `PERSON_MODE` | whether the agent reads the person's signed assertion: `off`, `optional` or `required`. `off`: the card lists nothing and nothing is verified. `optional`: the card lists `identity/v1`; a message with a valid assertion names the person, one with none is served and the agent acts as no person. `required`: a message with no valid assertion is refused. A bad assertion is refused in both, for a `schedules/v1` call too. Any other word is exit 78 | `off` |
| `PERSON_REQUIRED` | the card entry says `required: true`, so the orchestrator sends no message it cannot give an assertion to. `PERSON_MODE=required` implies it. `true` or `false`; with the mode `off`, `true` is exit 78 | `false` |
| `PERSON_ISSUER` | the assertions' `iss`, exactly as the orchestrator writes it: an http(s) URL with no query, fragment or trailing slash. Needed when the mode is not `off` | unset |
| `PERSON_AUDIENCE` | the assertions' `aud`: this agent's card URL, exactly as the orchestrator calls it. An assertion made for another card is refused. Needed when the mode is not `off` | unset |
| `PERSON_JWKS_URL` | where the orchestrator's keys are, its `/identity/v1/jwks.json`. They are fetched with a 5-second limit, no redirect and at most 16 KiB, kept 5 minutes and fetched again at most once every 10 seconds. Needed when the mode is not `off` | unset |

### The process's own leaf and the signature of a model call

Every profile can hold a signing leaf of its own (ADR 0109): a key made in memory at start, never written to disk or to
the environment, and a short certificate for it. The process is not dumpable (`PR_SET_DUMPABLE` 0, first thing in
`main`, logged), so a command run by the process cannot read the key. `LEAF_SOURCE` says where the leaf comes from. The
settings are shared by both profiles and read by every role.

| Variable | What it does | Default |
|---|---|---|
| `LEAF_SOURCE` | `issuer`: a CSR and the pod's projected service-account token go to the deployment's issuer (`leaf/v1`), and a new key and leaf are asked for at two thirds of each leaf's life. `files`: a PEM chain and its PKCS#8 key from files, for tests and for operators with their own tooling. `none`: no leaf, nothing is signed, readiness depends on no leaf. Any other word is exit 78 | `none` |
| `LEAF_ISSUER_URL` | with `issuer`: the issuer's in-cluster address, an absolute `http` or `https` URL. Without it, exit 78. Set with another source, exit 78 | unset (required with `issuer`) |
| `LEAF_ISSUER_AUDIENCE` | with `issuer`: the issuer's name, the audience of the projected token | `another-idp` |
| `LEAF_TOKEN_PATH` | with `issuer`: where the kubelet projects the token; read at every request, because it rotates | `/var/run/secrets/another/issuer/token` |
| `LEAF_CHAIN_FILE`, `LEAF_KEY_FILE` | with `files`: the PEM chain, leaf first, and the leaf's PKCS#8 PEM key; read again at each renewal. Without them, exit 78. Set with another source, exit 78 | unset (required with `files`) |

`none` is the default because a local run has no issuer and the issuer's address has no safe default. The chart sets
`issuer`. Where a deployment holds a leaf, the default of `MODEL_AUTH` is `leaf`.

**Readiness follows the leaf.** `GET /readyz` answers 200 while the process holds a leaf that has not ended, and 503
before the first leaf and after the last one ended (the process stops signing then). The route is public and is on the
listener of `/healthz`, which stays liveness. With `LEAF_SOURCE=none`, `/readyz` answers 200.

**`MODEL_AUTH=leaf`.** Each model call is signed in process with the current leaf, on the compact signed wire of
`adam-cose-stream` (`application/vnd.another.cose+cbor-seq; v=1`). The claims name the method, the request's path
(without the query) and the body's content type (`application/json`); `exp` is 60 s from the signature and never past
the leaf's end. A body of at most 4,096 bytes is one signed message. A larger body is a signed stream of 16 KiB
chunks, and the request carries `Stream-Header`, the base64url of the head. A call is signed again at each attempt,
with a new nonce. No key and no bearer is sent. `X-Run-Id`, `Prompt-User-Signature` and `Prompt-Binding` are sent
unchanged beside the signature. With no valid leaf the call fails with a transient error and nothing is sent. The
gateway's refusals park the run as they do for the injector (`missing_identity` and `signature_refused` on a timer,
`prompt_expired` until the person's next message).

### The person's signature

The person's device signs each prompt; the agent passes that signature to the model gateway on every model call of the
run, byte for byte, as two headers beside `X-Run-Id`:

| Header | Content |
|---|---|
| `Prompt-User-Signature` | the person's COSE envelope, base64url, from the `user` member of the `prompt-statement/v1` entry of the message (at most 1,024 characters) |
| `Prompt-Binding` | the base64url CBOR preimage of the envelope's payload, from the `binding` member (at most 1,368 characters, 1 KiB decoded) |

The agent checks only their shape. The gateway recomputes the payload from the binding, checks its age and verifies the
signature. A newer message of the run brings a new pair that replaces the old one. A run with no pair sends neither
header, and the gateway refuses the call. The gateway's refusals map to a run state: `prompt_expired` parks the run
until the person's next message, `prompt_signature_invalid` and `prompt_signature_required` do not park it
([the gateway page](02-the-model-gateway.md), [the extension](../extensions.md)). The card lists
`prompt-statement/v1` with `MODEL_AUTH=injector` and with `MODEL_AUTH=leaf`. The leaf alone bills no one: the person's
envelope still says who pays.

**Retired settings.** These are exit 78 on every role, from the environment or from `adam.yaml`, with a line that
names the setting: every `TURN_*` variable (`TURN_SIGNING_KEY_FILE`, `TURN_SIGNING_KEY_ID`, `TURN_VERIFY_KEYS_FILE`),
every `RUN_CERT_*` variable (`RUN_CERT_ISSUER` and the rest), and their file keys `signing.turn.*` and `run_cert.*`.
The `coder-signed` image and the `run-signer` sidecar are gone. A deployment that sets one removes it and sets
`LEAF_SOURCE`. The card's key (`A2A_CARD_SIGNING_*`) is a different thing and stays.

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
| `UPLOADS_INLINE_MAX_BYTES` | the largest file the agent sends inline (`uploads/v1`: a larger one asks the orchestrator for an upload slot), a whole number of bytes from 1 to 268435456 (256 MiB); set it to the orchestrator's `artifacts.maxFileBytes`. The card lists the extension with no `params`. The same number decides, in `adam-coder`, `share_file`, and in `adam-agent`, `share_text` and the files of a `files: true` MCP result: over it they go by reference when the run can upload, else they are refused. The agent folder's `limits.max_inline_upload_bytes` wins over it; the chart value is `uploads.inlineMaxBytes`. A malformed or out-of-range value: a startup problem, exit 78. Read by every role that serves A2A | 10 MiB |
| `DEFAULT_LOCALE` | the agent's default language, one well-formed BCP 47 tag (at most 64 bytes): the card lists `locale/v1` with it ([ADR 0069](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0069-the-interface-language-is-a-hint-and-a-hint-is-all-it-is.md)). Unset: the card lists nothing. A malformed tag: a startup problem, exit 78. Read by every role that serves A2A. In the chart: `config.extraEnv` | unset |
