# How the client behaves

Each run gets its own job id, `batch:<batch id>#<base64url of the run's job key>`. A run polls and cancels with its own
signature and reads only the line of its key (`custom_id`) from the output or error file. A one-run batch's id has no `#`;
both kinds poll the same way.

**Who is mixed.** A call is mixed only when the run's credentials carry the person's pair for it. That means the call names a run, and the provider ([`InjectedRun`](../../../crates/adam-model/README.md)) gives a `Prompt-User-Signature` and a `Prompt-Binding`.
A call with a `Project-Pledge` is not mixed: a line has no place for it, and the person who wrote would be charged.
Any other call takes the **one-run path**, where the gateway refuses it, so the refusal comes back as that call's error.
**A call is never dropped and never sent under another run's name.**

**Cancel.** One run's `cancel` does not touch the others: the run abandons its line and ignores the result. The provider's
batch is cancelled only when this process knows every line is cancelled. A process that did not make the batch (a restart)
cannot know the other lines, so it **never** cancels a mixed batch. The cost is a batch that runs although every run gave
up, never a lost answer.
