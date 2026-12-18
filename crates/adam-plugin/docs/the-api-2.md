# The API (2)

| Item | What it is |
|---|---|
| `Plugin` | `name`, `message_received`, `model_request` (inside the `model:<turn>` step: it sees `kind` — `Turn` or `Compaction` — and may rewrite `temperature`, `top_p`, `max_output_tokens`, `metadata`, `headers` and an `extra_body` of the call, or `Stop` the run; a header whose name looks like a credential or a body member the client owns fails the run; a replay asks none), `compaction_before` (inside the `compact:` step: it may add `context` to the summary request, or `Deny` it and the history is shortened instead), `run_ending` (`Deny` keeps the run going with the reason), `before_tool` and `after_tool`, each with a do-nothing default, so a plugin that cares about one point implements one method; a plugin whose `before_tool` may `Ask` also says which tools with `asks_about(tool)` (default `false`): the loop runs such a call by itself, so a reply of several is asked one after another, in the model's order, each with its own answer |
