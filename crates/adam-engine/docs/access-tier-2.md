# Access tier (2)

* **`Say::with_tier`** is the tier of that message's run: `plan`, `edits`, `auto` or `bypass`. It holds until a later message
  names another, and the conversation's next run starts on `auto` again. The engine never raises it on its own.
* **`EngineBuilder::max_access_tier`** is the highest tier a message can work under (default `auto`, as `MAX_ACCESS_TIER` of
  the served agents): a higher one works under it.
* **The agent keeps to it**, in code: every agent of the engine, subagents included, carries an
  [`AccessTierSource`](../../adam-assembly/README.md), and a call to a tool above the tier is refused with the reason as its
  result and never runs. A host's own tools count by name: `read_file`, `list_files`, `questions`... need `plan`;
  `write_file`, `edit_file`, `apply_patch` need `edits`; a tool of an MCP server (`<server>__<tool>`) is `plan` when its
  name starts with `get_`, `list_`, `search_`, `read_`..., and anything else needs `auto`: an unknown tool is never offered
  to a person who asked only for a plan. The tier limits what the model does through its tools; it does not confine a
  command a tool runs.
* **Proof:** `tests/access_tier.rs` (a `plan` message refuses the tools above it, `edits` keeps the edit tool, the cap
  holds).
