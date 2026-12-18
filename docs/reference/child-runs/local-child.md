# A local child

- **The child id is derived.** `child_run_id(parent, key)` is a UUID (version 8) from a SHA-256 over the parent id and the
  key, as the A2A adapter derives task ids. `ToolCtx::child_run_id()` gives it for the current call. A tool that runs
  again (crash, lost lease, retry) asks for the same child. And `start_child` (`start_with_id` plus the parent) answers
  `false` and leaves the first alone. The tool's only side effects are that creation and reads.
- **The message is deduplicated by its id.** `Inbound::id` is the child's run id. The `LlmAgent` matches it to the run it
  waits for and uses it once (the wait clears in the same commit). It drops every other message.
  Examples: a copy of a used one, a message for another run, one that does not parse, one not final. Such messages are never
  user text.
- **The answer.** A finished child's `output.text`, else its output as JSON, is the tool result. A `Failed` child, a
  cancelled one (`cancelled: <reason>`), one whose state cannot be read and one that was purged give an error result
  (`the run failed: <why>`). The model sees it and the run goes on. Nothing in the parent fails because a child did.
- **Who may be asked about.** `Ctx::child_status` answers only for children of the calling run. An id of another parent's
  run (or none) is a permanent error: no reading unrelated results. And a derived id that collided with a stranger's run
  fails loudly.
