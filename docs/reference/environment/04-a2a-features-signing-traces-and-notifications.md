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

### Signing is a build

Model-call signing is compiled in or not, never a switch. **The default build does not sign**: it is the image
`ghcr.io/vymalo/another-adam-rs/coder`, and given any `TURN_SIGNING_*` or `RUN_CERT_*` setting, from the environment or
from `adam.yaml` (`signing.turn.*`, `run_cert.*`), on any role, it exits 78 with a line that names the setting and says
that this build does not sign and to use the signed image. It never ignores one. **The signed build** (`--features
signing`, the image `ghcr.io/vymalo/another-adam-rs/coder-signed`, the same tags) signs every model call, in process, and
takes **exactly one signing source**: the turn key below, or the run certificates after it. On a role that calls a model
(`all`, `worker`) no source is exit 78 (`no signing source is configured ...`), so a signed deployment can never run
unsigned; two sources are exit 78 on every role (`TURN_SIGNING_KEY_FILE and RUN_CERT_ISSUER are both set ...`). A control
plane calls no model, so it needs no source. The card's key (`A2A_CARD_SIGNING_*`) is not part of this: any build reads it.

### Turn signing

In the signed build, adam signs **every model request** with the turn key when one is given: each call carries `Turn-Signature`, adam's
signature of that request, a detached `COSE_Sign1` over its run, method, path, query, the SHA-256 of its exact body
and the prompt's 8-byte nonce, with the time and a nonce in its header, beside `X-Run-Id` and the run's prompt headers
([ADR 0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md), *Amended 2026-12-01 (the request signature as COSE)*).
Read with the model's configuration, so by every role that calls a model (`all`, `worker`). A run with no prompt
statement is signed with the prompt's nonce `null`; a call adam cannot sign is not sent, a run whose prompt value is a
JWS included ([errors](../errors.md)). Signing the turns of a run's history (slice T3) does not exist yet; slice T2 will make
the key required. The turn key is not the card's key.

| Variable | Meaning | Default |
|---|---|---|
| `TURN_SIGNING_KEY_FILE` | a PKCS#8 PEM Ed25519 private key (`-----BEGIN PRIVATE KEY-----`, `openssl genpkey -algorithm ed25519`), mounted from a Secret. Set: every model call is signed (signed build only; the plain build exits 78). A file that cannot be read, a public key or a key that is not Ed25519: exit 78 | unset: this source is off (the signed build then needs `RUN_CERT_*`) |
| `TURN_SIGNING_KEY_ID` | the `kid` of its signatures: the vault reference `vault:<name>#v<n>`, or the id a registry knows the key by (printable ASCII, at most 256 bytes); without the key file: exit 78 | the key's RFC 7638 thumbprint |
| `TURN_VERIFY_KEYS_FILE` | a JWKS of the public keys of earlier versions, each with its `kid` (`kty` `OKP`, `crv` `Ed25519`; a private member `d` is refused), and `revoked`, a list of the ids no longer accepted; not secret (a ConfigMap). Read and checked with the key; used to verify a history (T3); without the key file: exit 78 | the signing key's own public key only |

## Run certificates (`adam-service`)

In the signed build a run can sign its model requests with a certificate of its own instead of the process turn key
([ADR 0086](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0086-a-run-signs-its-model-requests-with-a-certificate.md) decision 6, A3). The
variables are read with the model's configuration (`ModelConfig::run_cert`, `RunCertSettings`), so by the roles
that call a model (`all`, `worker`). **Nothing is on unless every required variable is set**: a half-set
configuration is exit 78 naming the variable, and so is one set beside `TURN_SIGNING_KEY_FILE` (one source only). All
unset is a run-certificate source that is off: the signed build then needs the turn key, and the plain build needs
none (it refuses any of these variables).

| Variable | Meaning | Default |
|---|---|---|
| `RUN_CERT_ISSUER` | which adapter issues the chain: `broker` (the internal contract v1), or `openbao` (the PKI mount directly, A6); anything else is exit 78 | required with the others |
| `RUN_CERT_OPENBAO_MOUNT`, `RUN_CERT_OPENBAO_ROLE`, `RUN_CERT_OPENBAO_AUTH_MOUNT`, `RUN_CERT_OPENBAO_AUTH_ROLE` | the OpenBao adapter's own settings, read only when `RUN_CERT_ISSUER=openbao`: the PKI mount (`pki`) and the role that signs a run's request (**required**), the auth mount (`kubernetes`) and the Kubernetes-auth role the pod logs in as (**required**); a missing role is exit 78. **The role must pin the SAN to the caller** — a role that signs whatever the pod presents turns a compromised pod into a CA for its own identity; that property is the deployment's to enforce (*unverified* against OpenBao's documentation) | `pki`, `kubernetes`; the roles are required |
| `RUN_CERT_ISSUER_URL` | the broker's base URL; adam posts to `{URL}/internal/runs/{run}/certificate` (a path prefix on the URL is kept) | required |
| `RUN_CERT_TOKEN_FILE` | the projected service-account token, **re-read on every call**, never from the environment's value; never in a log, `Debug` or an error | required |
| `RUN_CERT_CA_FILE` | a PEM bundle trusted for the broker beside the system roots; a file that cannot be read or holds no certificate is exit 78 | unset: the system roots |
| `RUN_CERT_RENEW_FRACTION` | when the run's key is replaced: `n/d`, strictly between 0 and 1 | `2/3` |

The signed build signs in process: a run's first model call makes the run's key and asks the issuer for its
certificate, every later call is signed with that key, and it is replaced at `RUN_CERT_RENEW_FRACTION` of the leaf's life.
The leaf names the person and the run, and the person is the `sub` of the run's prompt statement, so a call with no
statement, a COSE statement (which carries no person) or a `sub` a certificate cannot name is refused before it is sent,
and a run keeps its person (a second person on the same run is refused, never re-keyed). No sidecar is needed: the
[`run-signer`](07-the-run-signer-egress-git-sandbox-and-local-stack.md) sidecar remains for an agent that holds no key.
The broker's contract is v1: `{"v":1,"csr":"<base64 DER>"}`
in, `{"v":1,"chain":["<base64 DER>", …]}` out, and the refusals `400` (`Invalid`), `401`/`403`
(`Unauthenticated`), `429`/`5xx` (`Transient`). Source: [`adam-run-cert-broker`](../../../crates/adam-run-cert-broker/README.md).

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
