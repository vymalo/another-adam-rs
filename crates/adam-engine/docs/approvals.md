# Approvals

A hook of the host asks the person before a tool call runs; the host answers yes or no (ADR 0047
slice 5, over ADR 0050 slice H8).

```rust
impl Plugin for AsksBeforeWriting {
    fn name(&self) -> &str { "asks" }
    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        Ok(PluginDecision::Ask("Write this file?".into()))
    }
}
let engine = Engine::builder(store, agent, model, "m").plugin(AsksBeforeWriting).start().await?;
// the stream says EngineEvent::ApprovalAsked(request), or get says RunState::AwaitingApproval:
engine.approve(run, &request.call_id, Decision::Approve).await?;   // or Decision::refuse_because("not now")
```

- **State.** `RunState::AwaitingApproval`, not `Waiting`: show a yes and a no, since only a clear yes runs
  the call. `RunInfo::approval` holds `call_id`, `tool`, `question`, `arguments`.
- **What is shown.** `arguments` are the step input, scrubbed by the `EngineBuilder::step_io` redactor, cut
  to 4 KiB. Without a redactor they show as given: a host whose tools see secrets sets one.
- **Events.** `ApprovalAsked` once per approval (a stream opened on a waiting run starts with it);
  `ApprovalAnswered { call_id, approved }` once the store has the answer, a no maybe after the model's next words.
- **Answering.** `approve` needs the run to await that call (else `NotAwaitingApproval`, `Finished`,
  `NotFound`). `answer`, `steer` and `send` reach an approval as text. A yes, a replay or a restart never asks again.
- **Who is asked.** A child run that may not ask the person, and a schedule firing, read `Ask` as `Deny`.
