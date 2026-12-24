# Roadmap: missing, agent and A2A features

Part of the [roadmap](../../ROADMAP.md). None has a card yet.

| What | Why it matters |
|---|---|
| A folder's own `compaction` subagent (ADR 0044, slice 9) | compaction is a single summary today |
| Images out, made by the model | deferred by the owner until a provider is named |
| Encrypted webhook credentials, an extended card per caller | A2A push notifications (ADR 0030) |
| A setting that lists the tools that ask for approval, with a time limit; only a hook asks today | approve one command of a remote run |
| A plain subagent asks the person; the person talks to a running subagent | reach and steer a helper |
| An answer's sources, as an event | show where an answer comes from |
| The files a run changed, with line counts (`Worktree::diff_stat`, never called) | show what a run changed |
| Code in a question's option (`QuestionOption`) | choose between two fixes by their code |
