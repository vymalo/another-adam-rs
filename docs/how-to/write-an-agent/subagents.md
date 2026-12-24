# Write an agent: subagents

Part of [what goes in the folder](what-goes-in-the-folder.md).

* **A subagent inherits nothing**, and without `tools:` it has none.
* A tool that asks the person may be in its `tools:`. The question reaches the person only in a kept-open session
  whose client shows child sessions (ADR 0045 decision 9). Elsewhere the model is told nobody can answer.
* A file copied from `.claude/agents/` parses unchanged, but its `tools` must name adam's tools.
* **A subagent is no tool.** The parent starts it with `subagent_start` (`wait: true` returns its answer). A `tools:`
  that names a subagent stops the load (exit 78; ADR 0089).
* **`subagents/compaction.md` is no helper.** It says [how a long history is summarised](../../reference/agent-files/compaction.md).

More: [remote subagents and references](remote-subagents-and-references.md).
