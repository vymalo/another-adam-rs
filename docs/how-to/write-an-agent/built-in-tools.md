# Write an agent: the tools every agent has

Part of [what goes in the folder](what-goes-in-the-folder.md). Whatever its `tools:` says, an agent has:

* `questions`, `show` and `ui_catalog`: the person's screen.
* `plan_work`, `plan_check`, `plan_add`: a checklist the person sees. Say in the instructions when to plan (for
  example, three or more steps). With a `tools:` list, name `plan_*` to keep them.
* The tools of its MCP servers (`<server>__<tool>`), and one `load__group__<server>` per server with a `when`.
* `load_skill` and `read_skill_file` when it has skills. A folder with no `skills:` has every skill it holds;
  `skills: []` turns them off.
* The six session tools (`subagent_start` and others), with subagents or without: then one target, `general`, a copy
  of the agent ([agent files](../../reference/agent-files.md#the-general-subagent)).
* `current_time`: `epoch_ms` and `utc` (RFC 3339). Never behind a loader; callable on the `plan` tier.
