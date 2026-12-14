# The A2A server: what a client sees

How a task looks from outside: the methods and the two bindings, Swagger UI, follow-ups, continuing a finished task, push notifications, listing,
the extended card, the card's signature, and the three live streams (steps, text, reasoning). The request path itself is in
[Architecture](../architecture/06-runtime-view.md#request-in-events-out). Code: `crates/adam-a2a` (server),
`crates/adam-a2a-runtime` (backend over the runtime). Extensions: the `adam-a2a-extensions` skill and
[ADR 0006](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0006-a2ui-and-the-vymalo-extensions-in-adam-rs.md).

## On this page

* [Methods](#methods)
* [Two bindings, one handler](#two-bindings-one-handler)
* [The procedures on `/rpc`](#the-procedures-on-rpc)
* [Who the user is](#who-the-user-is)
* [An agent that calls another agent](#an-agent-that-calls-another-agent)
* [Push notifications](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#push-notifications)
* [ListTasks](#listtasks)
* [The extended card](#the-extended-card)
* [The card's signature](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-cards-signature)
* [A run that ends at its limit](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-that-ends-at-its-limit)
* [Follow-ups](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#follow-ups)
* [A run parked on the model](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model)
* [A new task that continues a finished one](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-new-task-that-continues-a-finished-one)
* [Steps](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#steps)
* [Which build answers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#which-build-answers)
* [The access tier](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-access-tier)
* [The interface language (`locale/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-interface-language-localev1)
* [The prompt statement (`prompt-statement/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-prompt-statement-prompt-statementv1)
* [The reasoning effort (`reasoning/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-reasoning-effort-reasoningv1)
* [The model a message picks (`model-pick/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-model-a-message-picks-model-pickv1)
* [Modes (`agent-mode/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#modes-agent-modev1)
* [Child sessions (`child-sessions/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1)
* [Commands (`commands/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#commands-commandsv1)
* [Tokens of each model call](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#tokens-of-each-model-call)
* [Images in](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in)
* [The artifacts of a run](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-artifacts-of-a-run)
* [Streamed text](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#streamed-text)
* [Reasoning](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#reasoning)

## Methods

All of A2A 1.0's methods are served on `/rpc` ([below](#the-procedures-on-rpc)) and, with `A2A_BINDINGS=standard`, over JSON-RPC and HTTP+JSON (`crates/adam-a2a/src/handler.rs`); what is optional is off
until a deployment turns it on, and says so in the card (*verified 2026-10-07* against
<https://a2a-protocol.org/latest/specification/>, §3.3.4: a capability that is false or absent makes its operations
answer with the matching error).

| Method | Needs | Off or missing |
|---|---|---|
| `SendMessage` (blocking), `SendStreamingMessage`, `GetTask`, `CancelTask`, `SubscribeToTask` | | |
| `ListTasks` | | |
| `CreateTaskPushNotificationConfig`, `GetTaskPushNotificationConfig`, `ListTaskPushNotificationConfigs`, `DeleteTaskPushNotificationConfig`, and `configuration.taskPushNotificationConfig` of a send | `A2A_PUSH_ALLOWED_URLS` | `PushNotificationNotSupported`; `capabilities.pushNotifications` is false |
| `GetExtendedAgentCard` | an extended card (`card.extended` of the agent folder) **and** bearer authentication | `UnsupportedOperation`; `capabilities.extendedAgentCard` is false |
| the card's `signatures` and `GET /.well-known/jwks.json` | `A2A_CARD_SIGNING_KEY_FILE` | no signature, no key set |
| The API catalogue at `GET` and `HEAD /.well-known/api-catalog` ([the reference](api-catalog.md)); any other method is `405` | always, by the service | `405` or `200`, no token |
| Swagger UI at `GET /docs` and the OpenAPI document at `GET /openapi.json`, both public | `A2A_DOCS=true` and `A2A_BINDINGS=standard` | `401` without a token, `404` with one |

## Two bindings, one handler

**The bindings are chosen, one by one** (`A2A_BINDINGS`: `signed`, `standard`, both or none; ADR 0108, amended 2026-12-06 by the owner). `standard`
is for callers that are not ours. Without it, the router has no `POST /` and none of the paths below, the card lists no interface of them, and the
docs are off. The card lists exactly the interfaces served: `JSONRPC` and `HTTP+JSON` with `standard`, then `COMPACT-COSE` (`/rpc`) with `signed`. The probes, the discovery documents
(`/.well-known/agent-card.json`, `jwks.json`, `api-catalog`) and `/internal/activity` stay.

`GET /internal/activity/revision` (`revision-activity/v1`) is served where `/internal/activity` is, behind the same bearer: `{"extension", "replayEpoch", "minReplayEpoch", "openRuns"}`. `openRuns` counts the store's open runs, a parked one included and a finished one not, that started on an epoch this build replays; a run of another epoch is another revision's. It is **omitted**, never `0`, when no agent is registered or the store answers no per-epoch counts (every built-in store does since ANR-1575, and an adapter that cannot says unknown, never `0`): a reader keeps the revision on anything but the number `0`. A store error is `503`. It holds counts and epochs only. The aliases of earlier drafts are `404` in both cases.

With `A2A_BINDINGS=standard`, every method is served over JSON-RPC (`POST /`, the method in the body) and over HTTP+JSON (A2A 1.0 §11, *verified
2026-10-07* against <https://a2a-protocol.org/latest/specification/>), by the SDK's `rest_router` over the same handler
([ADR 0031](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0031-swagger-ui-and-the-a2a-rest-binding.md)). The card lists `JSONRPC` first, then `HTTP+JSON`,
at the same URL (`PUBLIC_URL`): the REST paths are relative to it.

| Method | HTTP+JSON |
|---|---|
| `SendMessage`, `SendStreamingMessage` | `POST /message:send`, `POST /message:stream` (SSE) |
| `GetTask`, `ListTasks` | `GET /tasks/{id}?historyLength=`, `GET /tasks?contextId=&status=&pageSize=&pageToken=&...` |
| `CancelTask`, `SubscribeToTask` | `POST /tasks/{id}:cancel`, `POST /tasks/{id}:subscribe` (SSE) |
| the four push-config methods | `POST` and `GET /tasks/{id}/pushNotificationConfigs`, `GET` and `DELETE /tasks/{id}/pushNotificationConfigs/{configId}` |
| `GetExtendedAgentCard` | `GET /extendedAgentCard` |

* **Errors** are the HTTP status of the A2A error with a `google.rpc.Status` body whose `details` end with an `ErrorInfo`
  naming it (`TASK_NOT_FOUND` is 404, `TASK_NOT_CANCELABLE`, `UNSUPPORTED_OPERATION`, `PUSH_NOTIFICATION_NOT_SUPPORTED` and
  `INVALID_PARAMS` are 400, a backend failure 500). A missing token is `401` `UNAUTHENTICATED`.
* Requests may be `application/json` or `application/a2a+json`; answers are `application/json`. The paths of earlier drafts the SDK
  mounts (`/message/send`, `/tasks/{id}/cancel`, `/tasks/{id}/push-configs`, `/agent-card/extended`, ...) are `404`. `GET
  /tasks/{id}:subscribe` is still answered: it is how the official client spells `SubscribeToTask`.
* **Swagger UI** (`/docs`) documents both bindings: press **Authorize**, paste a token, then **Try it out**. For JSON-RPC,
  pick a method in the example dropdown. Swagger UI cannot show a stream as it arrives: a streaming operation's description
  gives the `curl`. The page loads nothing from another origin and the document holds no secret.

## The procedures on `/rpc`

The same methods are CrateStack procedures (ADR 0108), the schema `crates/adam-a2a/schema/a2a.cstack`:
`POST /rpc/procedure.<name>` on the compact signed wire (`application/vnd.another.cose+cbor-seq; v=1`), and nothing else: the bearer
token is no credential there, and a call that is not signed is refused with `401` before any task exists. The agent serves `/rpc` only
when `VERIFY_REDIS_URL` is set ([the settings](environment/04-the-check-of-a-call-on-rpc.md#the-check-of-a-call-on-rpc-and-who-the-user-is)). A `@stream` procedure answers a CBOR
sequence, one item per event. The handler is the one the other two bindings use, so a call gives the same result on all of them
(`crates/adam-a2a/tests/rpc_conformance.rs`).

| A2A method | Procedure | Answer |
|---|---|---|
| `SendMessage` | `sendMessage` | `SendMessageResult` (`task` or `message`) |
| `SendStreamingMessage` | `sendStreamingMessage` (`@stream`) | `StreamEvent[]` |
| `GetTask`, `ListTasks`, `CancelTask` | `getTask`, `listTasks`, `cancelTask` | `Task`, `TaskList`, `Task` |
| `SubscribeToTask` | `subscribeToTask` (`@stream`) | `StreamEvent[]` |
| the four push-config methods | `createPushConfig`, `getPushConfig`, `listPushConfigs`, `deletePushConfig` | `PushConfig`, `PushConfig`, `PushConfigList`, `Deleted` |
| `GetExtendedAgentCard` | `getAgentCard` | `AgentCardResult`: the extended card, or the public card when the agent has no extended one |

* **Values.** The A2A objects keep A2A's names (`messageId`, `contextId`, `TASK_STATE_*`, `ROLE_*`). The ids, the role, the state and the
  requests' own members are typed. The deep open members ride as `Json`, as the JSON binding writes them: the `parts` of a message, the
  `artifacts` and `history` of a task, the two event objects of a stream (`statusUpdate`, `artifactUpdate`), the `metadata` of
  everything and the card. Extensions (`agent-mode/v1`, `prompt-statement/v1`, `approval/v1`) ride inside unchanged. A list that is
  absent in A2A (`extensions`, `referenceTaskIds`, `acceptedOutputModes`) is empty in the schema.
* **Every input starts with five members**: `caller` (`sub`, `device`, `kind`), `thread`, `iat` (seconds), `envelope` (`user`, `binding`;
  optional) and `extensions` (what the `A2A-Extensions` header says on the other bindings). They say who asks: [who the user is](#who-the-user-is).
* **Errors** keep the A2A message and map the code to a CrateStack error: not found (`-32001`), conflict (`-32002`, `-32004`), bad request
  (invalid params and the other client errors), internal.
* **The client.** With the feature `client`, `adam_a2a::rpc::client` is the generated client and `adam_a2a::signed` the transport that
  signs each call with the caller's leaf and reads the answer form. `adam_a2a::rpc::convert` turns SDK values (`a2a-lf`) into the schema's
  and back.

## Who the user is

The signature says who sent a call: a sealed record of the identity provider, with a kind (`orchestrator`, `agent`, `phone`, `desktop`,
`web`). `identity.mode` (`IDENTITY_MODE`, ADR 0110) says for whom the call is. The user scopes tasks, memory and approvals; it replaces
the bearer token's `token-<index>` on `/rpc`. Every refusal happens before a task exists.

| | `stamp` (default) | `envelope` |
|---|---|---|
| Signed by | kind `orchestrator` | an in-house workload (`orchestrator`, `agent`) or the person's own device (`phone`, `desktop`, `web`; its owner must be the envelope's) |
| Reads | `caller.sub`, `thread`, `iat` (at most 300 s old, 60 s ahead) | the person's `envelope`: current, not denied `prompt` key; the binding's hashes equal the hashes of the envelope's `content` and `forwardedProps`; `iat` at most 300 s old, 60 s ahead |
| User | `caller.sub` | the owner of the envelope's key; a `caller.sub` that names another person is refused |
| Envelope | goes on to the model gateway unread | goes on to the model gateway unchanged |

A call signed by kind `agent` is checked as `envelope` whatever the mode, because only the orchestrator stamps. What the orchestrator
sends: in `stamp` mode, a call signed with its own leaf, `caller` (the edge's stamp), `thread`, `iat` of the moment it signs, and the
person's `envelope` for the gateway; in `envelope` mode, the same signature and the envelope, with `caller.sub` empty or the same person.
The binding of an envelope is `[agent, content_sha256, msg, props_sha256, thread]`, as the orchestrator signs it; the `envelope` of the input carries the person's `content` and `forwardedProps` so the agent can recompute it (the environment page has the order of the checks).

## An agent that calls another agent

A remote subagent (`a2a:` in a subagent file) whose card lists `COMPACT-COSE` is called on the compact signed wire with the caller's own
leaf (`adam-agent` gives its leaf to the assembly), and the call passes on the person's envelope unchanged: `user`, `binding`, and the
`content`, `forwardedProps` and `thread` the run kept from the call that brought it (ADR 0110, decision 3). There is **no silent
fallback**: such a card is called on that wire or the call is refused with a plain error, when the process has no leaf or the round has no
envelope. The standard bindings and the bearer are used only for an agent whose card offers only those.

Two limits to know when you deploy:

* **The envelope has a validity window** (`iat` at most 300 s old). A poll or a cancel of a long task, made after the window, is
  refused by the receiver. A cancel is best effort; the round still ends at its own time limit.
* **The receiver must list the agent the person addressed first** in its `identity.agent_names` (`IDENTITY_AGENT_NAMES`; the names an envelope's binding may carry).
  The binding names that agent, not the one that forwards the call; a receiver that lists only its own name refuses the call with
  `prompt_signature_invalid`.

## The document, as a file

[`docs/api/a2a-server.openapi.json`](../api/a2a-server.openapi.json) is the same document, committed so a site can render it
without a running server: [A2A server API](../api/a2a-server.md) lists every operation from it. It is built from one fixed
default card (a bearer token required; push notifications and the extended card off), so it changes only when the server's
code does. How it is held equal to the code, and how to rewrite
it: [the document, for agents](../../.agents/docs/reference/a2a-server.md#the-committed-document).

## ListTasks

The caller's own tasks (never another's, whatever the filters say), most recently updated first, by cursor.

| Field | Behaviour |
|---|---|
| `contextId` | only that context |
| `status` | only that state. `completed` is exact in the store; `failed`/`canceled`, `submitted`/`working`, `input-required` and `auth-required` are told apart by reading each candidate (at most 500 runs per page: a rare filter returns a short page and a token to continue) |
| `statusTimestampAfter` | the last change at or after it (inclusive) |
| `pageSize` | 50 by default, 1 to 100 (a larger value is clamped, zero and negative mean the default) |
| `pageToken` | the `nextPageToken` of a page of **the same caller and filters**; anything else, forged or not, is `InvalidParams` ("invalid page token") |
| `historyLength`, `includeArtifacts` | as in the specification: `artifacts` is omitted entirely unless asked |
| response | `tasks`, `nextPageToken` (empty on the last page), `pageSize`, `totalSize`: **exact without a status filter and for `completed`, an upper bound for the other states** (counting them exactly would read every run; the in-memory backend of `adam-a2a` counts exactly) |

The token is a cursor (the position of the last task), not an offset, and bound to the caller and the filters by a digest;
it is not signed, and a forged position can only move within the forger's own tasks.

Each candidate is built from the record the page returned (`adam_runtime::view_from_record`), not read a second time: a
runnable run at version 1 — the only row whose state can still turn from `submitted` to `working` because a worker claimed it —
also costs one lease read. A 50-task page is one count, one page and one lease read per runnable run at version 1 (submitted,
or claimed and still at version 1).

## The extended card

`GetExtendedAgentCard` returns the public card plus what the agent adds for authenticated callers: in an agent folder,
`card.extended` with a `description` (replaces the public one) and `skills` (added; the id of a public skill replaces it);
in code, `AgentCardConfig::with_extended_card` (which can add extensions too, and an extension only the extended card declares
can be activated by an authenticated caller). Only with bearer authentication: an anonymous server has none, the card says
`extendedAgentCard: false`, and the method answers `UnsupportedOperation`. The extended card holds no secret: put nothing
in it that you would not give every holder of a token.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md):

- [Push notifications](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#push-notifications)
- [The card's signature](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-cards-signature)
- [A run that ends at its limit](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-that-ends-at-its-limit)
- [Follow-ups](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#follow-ups)
- [A run parked on the model](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model)
- [A new task that continues a finished one](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-new-task-that-continues-a-finished-one)
- [Steps](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#steps)
- [Which build answers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#which-build-answers)
- [The access tier](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-access-tier)
- [The interface language (`locale/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-interface-language-localev1)
- [The prompt statement (`prompt-statement/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-prompt-statement-prompt-statementv1)
- [The reasoning effort (`reasoning/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-reasoning-effort-reasoningv1)
- [The model a message picks (`model-pick/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-model-a-message-picks-model-pickv1)
- [Modes (`agent-mode/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#modes-agent-modev1)
- [Child sessions (`child-sessions/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1)
- [Commands (`commands/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#commands-commandsv1)
- [Tokens of each model call](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#tokens-of-each-model-call)
- [Images in](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in)
- [The artifacts of a run](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#the-artifacts-of-a-run)
- [Streamed text](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#streamed-text)
- [Reasoning](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#reasoning)
