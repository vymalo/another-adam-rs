# Chained responses: what a request sends and what recovers it

For embedders and for whoever runs the gateway. The Responses wire of
[`adam-model-responses`](../../crates/adam-model-responses/README.md) keeps each response at the provider
and chains the next request to it, so a turn sends what is new and not the whole history. The owner decided
this on 2026-12-05. The agent's side, with the tests, is [the agent page](../../.agents/docs/reference/chained-responses.md).

## What a request sends

Every interactive call (`complete`, `stream`) is `store: true`. `ProviderTurn::response` keeps the id of the
response that made a turn, and a fingerprint (SHA-256) of every input item of its request plus its own output
items. A request chains to that id when all of these hold:

* the turn is bound to the request's model alias, wire and endpoint, as for replaying its items;
* it is the last such turn of the history;
* the first items of the history, up to the end of that turn, have the same fingerprint, so no compaction or
  edit has touched them;
* something new comes after it.

Then `input` holds only the items after the turn, and `previous_response_id` names it. A response does not carry
`instructions`, `tools` or `tool_choice` over, so every request sends them again. In any other case the request
holds the whole history, with `store: true` and no id, and its answer starts a new chain.

## When the provider forgot the response

An endpoint that answers HTTP `404` with the error code `response_not_found` (adam-gateway, *verified*
2026-12-05 in its source) or `previous_response_not_found` (OpenAI, *unverified*: from memory of the API, not
read from its reference) does not know the id: it expired, or was deleted. The client sends the whole history
once, as a new chain, and carries on. A second refusal is the call's error, class `NotFound`.

adam-gateway keeps a response for its `responses.retention` (60 days in production). It answers the same
code when an older response of the chain is missing, because it rebuilds the history of a chain from every
stored response in it.

## A provider that stores nothing

A provider that keeps no responses can answer `"store": false` in the response object, whatever the request
asked. The client then keeps no id for that turn: it is no chaining point, and the next request sends the whole
history, with no `previous_response_id`. A response without a `store` member, or with `true`, chains as before.

The client does not retry a refused `previous_response_id` in full unless the endpoint says the response is
unknown (the codes above). A `400` with another code, such as an endpoint that lists `previous_response_id` as an
unsupported parameter, stays an `InvalidRequest`: no verified error shape for it exists, and matching the message
text would be a guess. DeepInfra's Responses docs say it does not store responses and does not support
`previous_response_id` (*verified* 2026-12-06 from https://docs.deepinfra.com/apis/responses.md, no live call).

## A provider that ignores the id

A gateway can answer `200` to a request with `previous_response_id` and ignore the id: the model gets only
the new input, with none of the earlier context. Such a gateway does not echo the id in its answer, while
the Responses API of OpenAI is expected to (the response object and the `response.created` event both carry
`previous_response_id`; *unverified*: from memory of the API, not read from its reference).

So the client checks every chained call. For `complete` the response object must carry the id that was sent.
For `stream` the first event must be a `response.created` that carries it; the client reads up to that first
event and then decodes the whole stream, the bytes it read included, so no delta is lost. If the echo is
missing or different, the client drops that answer, logs one warning, and sends the call again with the whole
history, `store: false` and no id. Every later call of that client, and of its clones, is sent that way too.
A provider that echoes the id keeps its chain, and the call is sent once.

## Signed prompts

The person's envelope (`Prompt-User-Signature`, `Prompt-Binding`) goes in headers, never in the body. The
gateway checks that the binding hashes to the envelope, who the person is and how old the envelope is, and not
the body (*verified* 2026-12-05 in adam-gateway's `signed_agents.rs`). The workload's own signature seals
whatever body is sent. A chained body is signed and bound as a full one is.

## Not chained

* Background and batch calls are `store: false` and send the whole history.
* `ResponsesClient::with_chaining(false)` makes every call `store: false` with the whole history. A provider
  under zero data retention needs it.

## How much it saves

A chat of 10 turns, each with one tool call (two model calls), a 6 KB system prompt, 12 tools, a 2 KB tool
output and an 800-byte answer per turn: 571 KB of request bodies without chaining, 266 KB with it, 53% less.
With a 1.5 KB encrypted reasoning item per turn: 869 KB against 266 KB, 69% less. The last request goes from 45
KB (75 KB with reasoning) to 14 KB. The system prompt and the tools are sent every time, so they set the floor.
*Measured* 2026-12-05 against a mock, with these sizes as assumptions.
