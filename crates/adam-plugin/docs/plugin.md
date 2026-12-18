# adam-plugin: `Plugin` and `Decision`

`Plugin` has `name`, `message_received`, `model_request`, `compaction_before`, `run_ending`, `before_tool` and
`after_tool`. Each has a do-nothing default.

- `model_request` runs inside the `model:<turn>` step. It sees `kind` (`Turn` or `Compaction`) and may rewrite
  `temperature`, `top_p`, `max_output_tokens`, `metadata`, `headers`, `extra_body`, or `Stop` the run. A credential-like
  header or a body member the client owns fails the run. A replay asks none.
- `compaction_before` runs inside the `compact:` step. It may add `context` to the summary request, or `Deny`, and the
  history is shortened instead.
- `run_ending`: `Deny` keeps the run going with the reason.
- A plugin whose `before_tool` may `Ask` names those tools with `asks_about(tool)` (default `false`). The loop runs such
  a call alone, so a reply of several is asked one by one, in the model's order.

## `Decision`

`Continue`, `Deny(reason)`, `Ask(reason)`, `Stop(reason)`, `Act(action)`. The first other than `Continue` is the set's,
and a later plugin is not asked. **Except `Ask` at `before_tool`** (H8): later plugins are still asked, a later `Deny`,
`Stop` or failure wins, and of two asks the first stands. `reason()` is the carried text. `decides()` is false only for
`Continue`.

[`HookAction`](action.md): what `Act` asks the loop to do.
