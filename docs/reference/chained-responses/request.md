# What a request sends

Every interactive call (`complete`, `stream`) is `store: true`. `ProviderTurn::response` keeps the id of the response that
made a turn. And a SHA-256 fingerprint of every input item of its request plus its output items.

A request chains to that id when all hold:

- the turn is bound to the request's model alias, wire and endpoint, as for replaying its items;
- it is the last such turn of the history;
- the history's first items, up to that turn's end, have the same fingerprint (no compaction or edit touched them);
- something new comes after it.

Then `input` holds only the items after the turn, and `previous_response_id` names it. A response does not carry
`instructions`, `tools` or `tool_choice` over, so every request sends them again. Otherwise the request holds the whole
history, with `store: true` and no id, and its answer starts a new chain.
