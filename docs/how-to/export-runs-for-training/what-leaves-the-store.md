# Export runs for training: what leaves the store

Part of [export runs for training](../export-runs-for-training.md).

| Exported | Never exported |
|---|---|
| messages: what the person wrote, what the model wrote, tool calls and results | run and conversation ids (they become pseudonyms) |
| agent, status, times, turns, tool calls, tokens, model aliases | the conversation's context, the caller, the prompt statement, the session header |
| facets (`lang`, `dep`) and the outcome: error, artifact names, each pull request's number and `verified`, check verdicts | image bytes (an image becomes `[image]`) |
| a pseudonym of a pull request's repository | the pull request's URL, repository address and commit |
| reasoning, only when asked | secrets: every string is scrubbed of the deployment's secrets and known token shapes |
| the system prompt and tools of the last model call, when recorded (`tools_source: "recorded"`) | |

The messages a person wrote are exported. Export only threads you may train on: that is your call, not the code's.
An export is always a command someone runs; no worker or schedule exports.

A run from before model calls recorded their prompt and tools has none (`tools_source: "none"`): keep it out of a
tool-use dataset.

**A subagent's run is a record of its own**, with `parent` set to the parent's record. Since ADR 0089 slice C1 a subagent's child is a session with a conversation, which is what the exporter lists by. An earlier one has none and is not exported. Without `--agent`, subagents (`coder/reviewer`) are exported too.