# Approvals

ADR 0047 slice 5, over ADR
0050 slice H8: a hook of
the host's asks the person before a tool call runs, and the host answers with a yes or a no.

```rust
struct AsksBeforeWriting;
impl Plugin for AsksBeforeWriting {                                      // adam_engine::adam_llm_agent::Plugin
    fn name(&self) -> &str { "asks" }
    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        // `Decision as PluginDecision`: this crate's own `Decision` is the person's approval.
        Ok(if call.tool == "write_file" { PluginDecision::Ask("Write this file?".into()) } else { PluginDecision::Continue })
    }
}
let engine = Engine::builder(store, agent, model, "m").plugin(AsksBeforeWriting).start().await?;
// ... a run's stream says `EngineEvent::ApprovalAsked(request)`, or `get` says `RunState::AwaitingApproval`:
engine.approve(run, &request.call_id, Decision::Approve).await?;          // or Decision::refuse_because("not now")
```
