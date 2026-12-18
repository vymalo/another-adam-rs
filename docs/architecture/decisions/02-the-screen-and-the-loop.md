# Decisions: the screen and the agent loop

What a person sees, and how a turn runs. The text of each ADR is private to the maintainers; see the [index](../09-architecture-decisions.md).

| ADR | Title |
|---|---|
| 0014 | A `turn_output` answer is the run's answer |
| 0015 | Tools the orchestrator reports, long calls, and mentioned agents |
| 0020 | Reasoning is streamed beside the answer, kept nowhere by the agent, and sent back only when the provider requires it |
| 0027 | Every tool has a title for its step |
| 0034 | A turn that asks nothing completes, and a scratch project lives for the thread |
| 0035 | Questions carry a title, a description and typed options |
| 0036 | The coder keeps to the access tier the person picks |
| 0037 | Parallel subagent calls, and an editing worker for the coder |
| 0039 | The agent loop takes OpenCode's structure, and agents get plugins |
| 0044 | Paged tools and a stable prompt prefix; a plan, skills, commands and project context are built in |
| 0045 | A subagent can run in the background as a session the parent and the person talk to again |
| 0049 | The tool calls of a turn run at the same time |
| 0054 | A child session can be configured, edited and deleted, within what its folder allows |
| 0056 | A2UI v1.0 only, a hard cutover |
| 0066 | A first request is lean, and tools load in groups |
| 0069 | The interface language is a hint, and a hint is all it is |
| 0089 | Every child is a session, and the one-shot subagent tool goes |
| 0090 | A tool result is bounded when it is made, and a command that succeeds can say only that |
