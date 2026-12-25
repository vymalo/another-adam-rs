# Embed: approvals

Part of [embed adam in an application](../embed-in-an-app.md). A tool call can wait for the person's yes (ADR 0047
slice 5).

1. **Install the hook.** A `Plugin` whose `before_tool` answers `Decision::Ask(question)`, given with
   `EngineBuilder::plugin`. It runs in every agent. `Plugin::asks_about` names the tools it may ask about: several such
   calls in one reply are asked one after another, in the model's order. Without it, a call that asks beside others is
   refused and the model is told to call it alone.
2. **Render it.** The run is `RunState::AwaitingApproval` (not `Waiting`) and the stream says
   `EngineEvent::ApprovalAsked`. Both carry an `ApprovalRequest`: call id, tool, the hook's question and the call's
   arguments. A redactor (`EngineBuilder::step_io`) hides what it hides there too.
3. **Answer it.** `approve(run, call_id, Decision::Approve)` runs the call once; `Decision::Refuse(reason)` does not,
   and the model reads the words. An answer for another call, or a run that awaits none, is `Rejected`. Typed text reaches an approval
   too, but only a clear yes runs it: use buttons.

```rust
let engine = Engine::builder(store, agent, model, alias).plugin(AsksBeforeWriting).start().await?;
// on `EngineEvent::ApprovalAsked(request)`:
engine.approve(run, &request.call_id, Decision::Approve).await?;
```

![An approval, from the hook's ask to the answer](approval.svg)

The ask is recorded in the call's step: a restart or replay does not ask again, and an approved call never runs
twice. The wait has no limit here (`LlmAgentBuilder::approval_limit` sets one). A run nobody can answer (a firing, a child run) reads the ask as a refusal. An A2A client
answers with [`approvals/v1`](../../reference/extensions/approvals.md).
