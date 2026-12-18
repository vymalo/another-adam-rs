# The path of a task

A task is a run. A client sends JSON-RPC (or HTTP+JSON, same handler) to `adam-a2a`. It hands the request to a `TaskBackend` (`adam-a2a-runtime`), which starts or feeds a run. A worker advances the run one step at a time and commits each. The client sees SSE events.

![Request in, events out: the client, the server, the backend, the runtime, the store and the broadcast sink.](img/request-flow.svg)

## Inside the figure

* **Auth.** The server drops any client identity header and compares SHA-256 digests of the token in constant time. Bad, missing or duplicated credentials get `401` with `WWW-Authenticate: Bearer` and JSON-RPC error `-32000`.
* **Handler.** It sets `Caller.extensions` to the extensions the card declares and validates the message: parts not empty, role `ROLE_USER`.
* **Backend.** `default_inbound` gives an `Inbound`; the conversation is `subject:context id`. A message that names a command is expanded here (an MCP prompt asks its server with `prompts/get`). A refusal is invalid params or unavailable, and nothing is stored.
* **Runtime.** With an open run for the conversation, it commits the message into the inbox. Otherwise the starter's `init` gives the first state, and `create_run` stores it `Runnable` at version 1.
* **Stream.** The backend attaches to live events first, then reads the snapshot, so nothing is missed.
* **End.** The SSE stream ends after `completed`, `failed`, `canceled` or `input-required`.

Follow-ups, `referenceTaskIds`, steering, steps and streamed text: [A2A server reference](../../reference/a2a-server.md).
