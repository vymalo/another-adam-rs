# The `compaction` subagent

When a run's history nears its budget, the agent's model summarises it and the older turns leave.
`subagents/compaction.md` says what the summary must keep. Without it, Adam uses built-in words.

```markdown
---
description: Summarises a long run.
---
Summarise this run so far, in at most 800 words. Keep every invoice number and its amount.
```

![The history reaches its budget, the agent's model gets the last request and this prompt, and the summary replaces the older turns. If the call fails, old tool results are shortened.](compaction.svg)

It is a prompt, not a subagent: `subagent_start` does not offer it, and it does not replace
[`general`](general-subagent.md).

| | |
|---|---|
| File | `subagents/compaction.md` or `compaction/instructions.md`, or any subagent file with `name: compaction` |
| Applies to | the agent whose folder holds it, and its `general`. Another subagent needs its own |
| Model | the agent's own, with its last request plus this prompt, so the provider's cache still helps |
| Placeholders | the agent's own `vars:` |
| Other keys, `skills/`, `subagents/`, `mcp.json` | ignored, with a warning. `description` is optional |
| `a2a:`, or an empty body | an error: the agent does not start |

The loop still limits a summary to 4,096 tokens and 16 KiB. Code, not the prompt, adds the plan, the pinned
results and the skills and tools the run loaded.
