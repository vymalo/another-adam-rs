# Extensions

What an adam agent's card can list, what is served, and where each contract is written. For agents (tests, code, the
check): [Extensions: the evidence](../../.agents/docs/reference/extensions.md).

Extensions are optional: a client activates only listed URIs and ignores unknown ones. Activation: [The A2A server](a2a-server.md). Decision: ADR 0006.

Twenty-five URIs, one row each, in five tables. **Listed** says when the card carries the URI, on the coder
(`adam-coder`) and on a folder agent (`adam-agent`). **Served** says whether adam acts on it once a client activates it.
**Contract** is a page on [the system's site](https://vymalo.github.io/another-agentic-system/api/extensions) (*verified*
2026-11-26).

**Tables:** [UI and tools](extensions/ui-and-tools.md), [progress and cost](extensions/progress-and-cost.md),
[modes and sessions](extensions/modes-and-sessions.md), [person and model](extensions/person-and-model.md),
[files and revisions](extensions/files-and-revisions.md).

**Entries:** [questions](extensions/questions.md), [approvals](extensions/approvals.md), [identity](extensions/identity.md),
[prompt statement](extensions/prompt-statement.md), [schedules](extensions/schedules.md) (with
[pause and resume](schedules-v1.md)), [memory](extensions/memory.md), [what to read from it](extensions/notes.md), [and more](extensions/notes-2.md).

A check in `tools/docs-check` reads every URI the card builder defines in `crates/adam-a2a/src/extensions.rs` and fails
when these tables lack one, naming it. A new extension adds its row in the same change
([how the check works](../../.agents/docs/reference/extensions.md#the-check)).
