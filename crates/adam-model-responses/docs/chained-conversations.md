# Chained conversations

A request sends only the items after the last turn the provider holds, with its `previous_response_id`,
while the history still matches it (`ProviderTurn::response`); a provider that forgot the response gets
the whole history once. A response saying `"store": false` is no chaining point.

The client trusts a chain only while the provider echoes it: a chained call's answer must carry the
`previous_response_id` that was sent. A gateway that answers `200` and ignores the id gives the model the new
input alone. When the echo is missing, the client drops that answer, logs one warning, sends the call again
in full (`store: false`), and chains no more, clones included. That OpenAI's API always echoes the id is
*unverified*.
Rules, recovery, signed prompts: [Chained responses](../../../docs/reference/chained-responses.md).
