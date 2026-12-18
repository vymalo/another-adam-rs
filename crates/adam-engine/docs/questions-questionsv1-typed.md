# Questions (`questions/v1`), typed

* **Who is asked.** The hooks of `EngineBuilder::plugin`/`hooks` run in every agent; a child run that may not ask the
  person, and a schedule's firing, read `Ask` as `Deny` (H8), so only the conversation's own runs, and a kept-open
  child session's rounds, wait for an approval.
* **Not an A2A extension yet.** The engine is the host's; announcing approvals to A2A clients is a new extension (ADR
  0047's confirmed decision 4), not built.

## Questions (`questions/v1`), typed

When the `questions` tool (or a consent) parks a run on a set of questions, the host reads the set as a value and answers
with a value: no A2A part in its code. The contract is
[`questions/v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1/2-answers-and-helpers.md), section 11.
