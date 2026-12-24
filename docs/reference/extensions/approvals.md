# The approvals entry

`approvals/v1` shows a tool call that waits for the person's yes as data, and reads the answer by the call's id. The card
entry has no `params`. It says how an approval is asked, not that a tool asks: only a hook's `ask` does
([hook points](../hooks-protocol/points.md)), or a name in
[`APPROVAL_TOOLS`](../environment/05-the-agent-folder-and-export-02.md).

**The ask.** The `input-required` status keeps its words. A request that activated the extension also gets one data part
of `application/vnd.vymalo.approval+json`:

| Member | Holds |
|---|---|
| `callId`, `tool` | the call, 1 to 128 characters each, on one line |
| `question` | the hook's words, at most 4 KiB |
| `arguments` | what the call runs with, whole, at most 16 KiB; absent when it is not shown |
| `expiresAt` | when the call is refused if nobody has answered, RFC 3339; absent when the agent sets no limit |
| `argumentsCut` | `true` when anything is left out, masked or shortened, or holds a control character: offer no plain Allow |

**The answer.** A message that names the task, with one part of `application/vnd.vymalo.approval-answer+json`:
`{"callId", "decision": {"type": "allow"}}` or `{"type": "refuse", "reason"?}` (at most 500 characters).

**No answer.** `adam-agent` refuses a call after 24 hours: the model reads that nobody answered, and the task goes on by
itself, so a client reads it again after `expiresAt`. An answer delivered in time counts whenever the agent reads it.

**What is refused** (`InvalidParams`, nothing delivered):

- an answer for a call the task does not hold, a second or late answer, and one sent for an agent another agent asked:
  `the task does not wait for an answer to this call`. The same message sent twice is one answer;
- words from a request that activated the extension, while the call waits. Words it sent before the ask reach the
  model after the call;
- a malformed answer, one with other parts beside it, or one without the activation.

**In words only.** A client without the extension reads the question and answers `yes` in words, as before. So does every
client for a helper's call, for a name over the bounds, and for a call id the run already asked about.

A call in a run that another agent asked for is not run: no person is there to approve it.
