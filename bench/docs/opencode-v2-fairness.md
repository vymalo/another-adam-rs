# The bench: OpenCode V2 and fairness

Part of [OpenCode V2](opencode-v2.md).

Both agents get the same step limit, context window, cancel grace, **uid** (10001), and **CPU and memory**. The CPU and memory come from one setting (`lib/runtime.mjs`), recorded in the fingerprint and in the run record as `limits: runtime`. A task's `cpus` and `memory_mb` are for its environment check and grading, never an arm.

The clock starts when the agent starts (adam: the first message; OpenCode: the container). adam's `wallMs` stops at the decision. OpenCode needs no network to load its provider (*verified 2026-11-17*: it ran with the proxy dead and a new home).

## What cannot be made equal

The report says so:

* the tool guides in the prompts (the task sections are [shared](the-shared-system-prompt.md)), the tool sets, compaction, retries, prompt caching, LSP;
* subagents (adam's 40 turns, OpenCode's `task`);
* adam's check-cycle rule and pull request flow;
* OpenCode's process runs inside the sandbox, adam's outside;
* the one line of preamble, and the nudge against OpenCode's denied `question` tool;
* what a step limit means.
