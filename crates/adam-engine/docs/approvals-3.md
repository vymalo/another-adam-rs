# Approvals (3)

  approval in a stream (a stream opened on a waiting run starts with it); `EngineEvent::ApprovalAnswered { call_id,
  approved }` once the store has the answer: `true` when the call's step `tool:<call id>:approved` is journaled,
  `false` when the call has its answer in the history without that step (a no). The stream reads the store on a
  status, on the agent's `input_required` with `"approval": true` and on the end of the asked call's step; a no is
  not journaled, so its `ApprovalAnswered` may come after the model's next words. A reader that reads only after the
  answer hears `ApprovalAnswered` alone: an approval that no longer waits is not offered. A cancel says no answer.
* **The answer.** `approve(run, call_id, Decision)` checks that the run awaits that call's approval (else
  `NotAwaitingApproval`, `Rejected`, with the call it does await; `Finished` for an ended run; `NotFound`), then sends
  the plain follow-up `answer` sends, `yes` or the refusal's words, under the id `approval:<run>:<call id>:<version>`.
  `answer(run, say)`, `steer` and `send` to the conversation reach an approval too, as text. Every hook is asked only
  in the step that asked: neither the person's yes, nor a replay, nor a restart asks again (H8's journal).
