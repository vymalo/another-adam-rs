# A park on the model

A child's model call can park it (ADR 0067, decisions 4 and 5; [the A2A contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model)).
The parent shows the wait and wakes the child through itself.

- **The notice.** The child sends `adam.child.parked` after its own park commit (never from the runtime's look at a parked
  child, which parks it again without stepping it). Its id is the child's run id; its payload is not read. The parent reads
  the child's record in one read (`Ctx::child_look`).
- **The copy.** The parent keeps the wait beside its pending child (`PendingRun::model_wait`): the child's own, or the
  copy the child keeps of its own child. So a grandchild shows one level at a time. A front reads it at
  `/pending_wait/model_wait`. The copy clears when the parent forwards a resume and is rewritten at the next look.
- **The park.** A child waiting until woken makes the parent wait with **no timer**, as on a question. It cannot finish on its own, and a message to the root reaches its inbox anyway. A child on a timer keeps the parent's `wait_poll` look
  (60 s), the fallback for a lost end notice.

Resume, 401/403 and the coder's commands: [the resume](park-resume.md).
