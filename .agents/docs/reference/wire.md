# The wire: inventory, JSON paths, phases and guardrails

For people: [The wire](../../../docs/reference/wire.md). Read at `82a638fe` on 2026-12-07. The decision is ADR 0113;
nothing here is built.

## Counts

One route pattern is one endpoint; a procedure counts once.

| Servers | Count | Status today |
|---|---|---|
| Signed binding, `/rpc/procedure.<name>` | 11 | compact signed wire only, inner CBOR; parts as JSON values |
| Standard bindings: JSON-RPC (1) and HTTP+JSON (11) | 12 | standard, opt-in by `A2A_BINDINGS` |
| Discovery and docs: card, key set, OpenAPI, docs (2), API catalogue | 6 | standards-bound |
| Probes: `/healthz`, `/readyz` | 2 | standards-bound |
| `/internal/activity`, `/internal/activity/revision` | 2 | **a JSON answer to a first-party caller** |
| Egress proxy | 1 | a tunnel, not an API |
| **Total** | **34** | |

| Client calls | Count | Status today |
|---|---|---|
| The signed client of `a2a.cstack` | 1 | compliant; the orchestration layer uses it, adam's own callers do not yet |
| **JSON request bodies to a first-party server** | 4 | the remote subagent, the promotion delegate, the thread tools, the model calls |
| Standards-bound or third-party | 8 | other MCP servers, push targets, GitHub, OAuth, OTLP, Kubernetes, card fetches, presigned uploads |
| Not read here | 1 | the leaf issuer's CSR (`leaf/v1`), in the external `adam-leaf` crate: *unverified* |
| **Total** | **14** | |

## Inventory

| Item | Where | Encoding today |
|---|---|---|
| Router assembly | `crates/adam-a2a/src/server.rs:184-360` | the bindings `A2A_BINDINGS` names |
| Signed binding | `crates/adam-a2a/schema/a2a.cstack`; `crates/adam-a2a/src/call.rs:3`, `:287`; `crates/adam-a2a/src/call_verify.rs:33` (10 MiB) | `application/vnd.another.cose+cbor-seq; v=1`; `parts Json` |
| Refusal before the service | `crates/adam-a2a/src/call.rs:100` | **`application/json`** |
| Card's name of the binding | `crates/adam-a2a/src/card.rs:17` (`COMPACT-COSE`) | not a URI |
| JSON-RPC | `crates/adam-a2a/src/server.rs:297` | JSON, SSE |
| HTTP+JSON | `crates/adam-a2a/src/rest.rs:100-126` | JSON, SSE |
| Docs and OpenAPI | `crates/adam-a2a/src/docs.rs:107-115`, `crates/adam-a2a/src/openapi.rs` | JSON, HTML |
| API catalogue | `crates/adam-a2a/src/catalog.rs:524` | linkset JSON |
| Probes | `crates/adam-a2a/src/server.rs:192`; `crates/adam-service/src/leaf.rs:263` | text |
| Activity | `crates/adam-service/src/activity.rs` (`router`: both routes) | **JSON** |
| Signed client | `crates/adam-a2a/src/signed.rs` (`MESSAGE_MAX` 4 KiB, `STREAM_CHUNK` 16 KiB, `BODY_MAX` 16 MiB; whole body encoded in memory) | compliant |
| Remote subagent | `crates/adam-assembly/src/remote.rs:436-438` | **standard A2A, JSON, bearer** |
| Promotion delegate | `crates/adam-memory-a2a/src/delegate.rs:320-347` | **standard A2A, JSON, bearer** |
| Thread tools | `crates/adam-mcp/src/connection.rs:167`, `crates/adam-mcp/src/sign.rs:23`, `:96` | **MCP JSON-RPC, JSON**, detached `Request-Signature` |
| Model calls | `crates/adam-model-http/src/client.rs:263-305`, `:375`; `crates/adam-service/src/leaf.rs:290` (`MODEL_AUTH=leaf`) | **a JSON body** (inside the signature with `leaf`); `Accept: text/event-stream` |
| Push | `crates/adam-a2a/src/push/sender.rs:108` | JSON to a third-party webhook |
| GitHub | `crates/adam-code-host-github/src/github.rs` | JSON, third-party |
| OAuth | `crates/adam-model-oauth/src/lib.rs:641` | standard |
| Presigned upload | `crates/adam-ui/src/thread_tools.rs:330` | bytes to object storage |

## Every JSON path that starts or ends in adam

1. adam to the orchestration layer's thread tools: MCP JSON-RPC in JSON.
2. adam to the deployment's model endpoint: a JSON body, inside the signature with `MODEL_AUTH=leaf`, plain with
   `injector`; SSE answers.
3. adam to a first-party promotion delegate: A2A JSON-RPC or HTTP+JSON.
4. adam to a first-party remote subagent: A2A JSON-RPC or HTTP+JSON.
5. The platform's activity probe to adam: a JSON answer.
6. The orchestration layer to an adam agent on its `wire: a2a`: listed on that repository's page.

## Phases

One pull request per phase. The orchestration layer's phase 2 waits for phase 3 here.

| Phase | Change | Guardrail |
|---|---|---|
| 1 | `tools/json-paths.txt` lists paths 1 to 5; a CI step fails on a JSON request type or encoder in `adam-a2a` (client), `adam-assembly`, `adam-memory-a2a`, `adam-mcp` and `adam-model-http` that the list does not name, and on a list that grew | the step, shown failing on a planted `.json(` first; recording tests of each client crate's requests |
| 2 | The card names the signed binding by a URI in `supportedInterfaces[].protocolBinding`; the old name is listed beside it for one release | a card test on both names |
| 3 | `a2a.cstack` types the parts: `raw` is `Bytes`, `data` is a CBOR value, a file reference is a typed member; the `/rpc` refusals become the answer form | a conformance test: the same call on every binding gives the same task, bytes included |
| 4 | The remote subagent and the promotion delegate take `wire: compact` and use the signed client | paths 3 and 4 leave the list |
| 5 | The thread tools over the compact signed wire, inner CBOR, after the owner's answer on MCP | path 1 leaves the list |
| 6 | Model calls: inner CBOR, `Accept: application/cbor-seq`, once the model endpoint takes it | path 2 leaves the list |
| 7 | `/internal/activity` answers CBOR on `Accept`; a streaming encoder; chunks of up to 1 MiB; a per-replica body budget | path 5 leaves the list; a test that a 64 MiB call never holds more than one chunk unverified |

## Questions for the owner

1. The default of `A2A_BINDINGS`. An earlier decision kept the standard bindings off by default. The new rule says every endpoint
   supports both. The design keeps the default and relies on both being compiled into every binary.
2. The thread tools: CBOR inside the signature, which departs from MCP's UTF-8 rule, or UTF-8 JSON inside it?
