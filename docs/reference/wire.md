# The wire: standard bindings for every caller, the compact signed binding for first-party callers

For operators, embedders and whoever writes a client of an adam agent. The status is **planned**: the design was
accepted on 2026-12-07 as ADR 0113, and nothing below "Target" is built. The "Today" columns describe the code at
`82a638fe`. The inventory with file and line, the phases and the guardrails are on
[the agent page](../../.agents/docs/reference/wire.md).

## Two kinds of caller

- A **third-party caller** speaks standard A2A 1.0: JSON-RPC at `POST /` or HTTP+JSON, with SSE streams and a bearer.
  It reads the agent card, the key set, the OpenAPI document and the API catalogue as JSON. Nothing here changes it.
- A **first-party caller** is built by the same project: the orchestration layer, another adam agent, the platform's
  services. It calls the agent's own procedures on `POST /rpc/procedure.<name>`, on the compact signed wire. It
  **never sends a JSON request body**, and it reads CBOR.

Both reach the same handler, so a call gives the same result on every binding.

## Words

| Word | Meaning |
|---|---|
| **compact signed wire** | The request media type `application/vnd.another.cose+cbor-seq; v=1`, from the public `adam-cose-stream` crate. A body of 4 KiB or less is one `COSE_Sign1`; a larger one is a signed head and signed, chained chunks. |
| **inner type** | The type of the body inside the signature. For the procedures it is CrateStack's CBOR. It is never JSON. |
| **answer form** | An answer whose item 0 is unsigned and names the inner type, then the service's own items. |
| **signed binding** | The A2A methods as the procedures of `a2a.cstack`, served on `/rpc` (`A2A_BINDINGS` names `signed`). |
| **standard bindings** | JSON-RPC and HTTP+JSON (`A2A_BINDINGS` names `standard`). |

## The rules

1. **Both forms exist in every binary.** The shipped binary compiles the signed binding and the standard bindings in.
   A deployment lists the ones it serves in `A2A_BINDINGS`. One that serves third-party callers lists `standard` too.
2. **A first-party caller sends no JSON.** It signs with its leaf and sends the compact signed wire. A request without
   a body carries `Request-Signature`.
3. **Bytes are bytes.** On the signed binding a part's file content is a CBOR byte string, never base64 text.
4. **`Accept` chooses the answer.** A first-party caller reads the answer form, CBOR or a CBOR sequence. A third-party
   caller reads JSON and SSE.
5. **A refusal follows the caller.** A refusal of a signed call is CBOR. A third-party caller keeps the JSON envelope
   of its binding.
6. **Files out are references.** A file larger than the inline threshold leaves by `uploads/v1` and travels as a
   reference. A first-party caller asks for a presigned URL when it wants the bytes.
7. **Discovery stays JSON.** The agent card, the key set, the OpenAPI document and the API catalogue are JSON for every
   caller.

## The agent's endpoints

| Endpoint | Today | Standard, kept | Target for first-party callers |
|---|---|---|---|
| `POST /rpc/procedure.<name>`, 11 procedures | the compact signed wire only, inner CBOR; parts are JSON values, so bytes are base64 text; a refusal before the service is JSON | not served: the standard bindings are its twin | the same wire; parts typed, bytes as byte strings; refusals as CBOR |
| `POST /`, JSON-RPC | JSON in, JSON or SSE out, bearer | unchanged | not used by first-party callers |
| HTTP+JSON, 11 routes (`/message:send`, `/tasks/{id}` and the rest) | JSON in, JSON or SSE out, bearer | unchanged | not used by first-party callers |
| `GET /.well-known/agent-card.json` | JSON | unchanged | unchanged; the signed binding is named by a URI |
| `GET /.well-known/jwks.json`, `GET /openapi.json`, `GET /docs/`, `/.well-known/api-catalog` | JSON or HTML | unchanged | unchanged |
| `GET /healthz`, `GET /readyz` | text | unchanged | unchanged |
| `GET /internal/activity` and `GET /internal/activity/revision`, its own listener | JSON answer, bearer | none: only first-party callers | a CBOR answer when `Accept` asks for it |
| The egress proxy | a TCP tunnel | unchanged | unchanged: not an API |

## What an adam agent sends

| Call | Today | Target |
|---|---|---|
| Another agent of ours, as a remote subagent | standard A2A, JSON, bearer | the signed binding, when the configuration marks the agent as first-party |
| The memory promotion delegate | standard A2A, JSON, bearer | the signed binding, when the delegate is first-party |
| The orchestration layer's thread tools | MCP JSON-RPC in JSON, with a detached `Request-Signature` | MCP over the compact signed wire, inner CBOR |
| The deployment's model endpoint, `MODEL_AUTH=leaf` | the compact signed wire around a JSON body; SSE answers | inner CBOR, and `Accept: application/cbor-seq`, once the endpoint takes it |
| The deployment's model endpoint, `MODEL_AUTH=injector` | a JSON body | the same move, through the injector |
| A provider's model endpoint with a key | the provider's JSON | unchanged: third-party |
| Other MCP servers, push targets, GitHub, OAuth, OTLP, Kubernetes, presigned uploads | each one's own protocol | unchanged: third-party or standards-bound |

## A call on the signed binding

```mermaid
sequenceDiagram
  accTitle: A first-party caller sends a large message to an adam agent on the signed binding
  participant O as First-party caller
  participant A as adam agent
  participant R as Runtime
  O->>A: POST /rpc/procedure.sendStreamingMessage, signed stream, chunks of at most 1 MiB, inner CBOR
  A->>A: check the declared total, then verify each chunk
  A-->>O: 401 unsigned, unknown key or replay
  A-->>O: 413 over the body limit, 503 when the body budget is spent
  A->>R: the decoded call, the caller's stamp
  R-->>A: task events
  A-->>O: the answer form, then a CBOR sequence of stream responses
```

```mermaid
stateDiagram-v2
  accTitle: The lifecycle of a signed call, from received to answered or refused
  [*] --> Received
  Received --> Refused415: not the compact signed wire
  Received --> Refused413: declared total over the limit
  Received --> Verifying
  Verifying --> Refused401: bad signature, unknown key, replay
  Verifying --> Busy503: the replica's body budget is spent
  Verifying --> Refused413: the stream passes the limit
  Verifying --> Decoding: every chunk verified
  Decoding --> Refused400: malformed CBOR
  Decoding --> Running
  Running --> Answered: answer form and CBOR items
  Refused415 --> [*]
  Refused413 --> [*]
  Refused401 --> [*]
  Busy503 --> [*]
  Refused400 --> [*]
  Answered --> [*]
```

## Large bodies

| Rule | Value |
|---|---|
| The ceiling of the compact signed wire | 64 MiB |
| A call on the signed binding | 10 MiB by default, unchanged; the caller's transport signs at most 16 MiB |
| A chunk | at most 1 MiB; the server holds one chunk while it verifies it |
| A file over the limit | `uploads/v1`: a presigned `PUT`, then a reference |

The server refuses a declared total over its limit before it reads. It verifies each chunk as it arrives and never
holds a whole unverified body. A per-replica byte budget answers `503` with `Retry-After` when it is spent. Today's
encoder holds the whole body in memory; a body of more than a few MiB needs a streaming encoder first.

## What A2A allows

*Verified 2026-12-07* in the A2A specification at release 1.0.0 (`docs/specification.md` of `a2aproject/A2A`, commit
`33e0c1a`).

- **A custom binding is allowed.** Section 12 lets an implementer add one. It must carry every operation, keep the data
  model and its meaning, and be documented. The signed binding is one; it is not an extension.
- **Binary data needs a stated encoding** (section 12.2). The signed binding states CBOR byte strings.
- **A custom binding is named by a URI** (sections 5.8 and 12.7, a SHOULD), with a new URI for a breaking change. The
  card lists the signed binding as `COMPACT-COSE` today. The target names it by a URI and keeps the old name for one
  release.
- **Service parameters** must be carried in a stated way (section 12.3). The signed binding carries the activated
  extensions in the input's `extensions` member.
- **Extensions ride unchanged** (section 4.6). Their metadata members travel inside the signed binding as they do in
  JSON.
