# adam-model-responses: chained conversations

A request sends only the items after the last turn the provider holds, with `previous_response_id`, while the history still matches (`ProviderTurn::response`). A provider that forgot the response gets the whole history once. A response saying `"store": false` is no chaining point.

The client trusts a chain only while the provider echoes it: a chained call's answer must carry the `previous_response_id` that was sent. A gateway that answers `200` and ignores the id gives the model the new input alone. When the echo is missing, the client drops that answer and logs one warning. It sends the call again in full (`store: false`) and chains no more, clones included. That OpenAI always echoes the id is *unverified*. Rules, recovery, signed prompts: [Chained responses](../../../docs/reference/chained-responses.md).

## Binding

A turn is bound to **model alias, wire and endpoint**. The endpoint id is `responses:` and a fingerprint of the base URL (chat is `openai:`), so one URL on two wires is two bindings. A turn's items are in `ProviderTurn::items`, each call's item id in `ToolCall::opaque` as `item_id`. They go back only to the same binding. Elsewhere the request is rebuilt from neutral fields, so a switch loses the reasoning and nothing else.

The journal's size: [journal size](journal.md).
