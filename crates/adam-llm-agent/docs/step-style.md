# Step labels and progress

**Give every tool a label** (ADR 0027): `edit_file` is a name for the model, not a word for the person. `Tool::step_style` returns `StepStyle { kind, label, icon }` (default: kind `tool`, the name as label, no icon). An MCP tool's `title` is its label.

```rust
#[tool(step = "subagent", label = "Hand to the helper", icon = "agent")]
async fn delegate(ctx: &ToolCtx, task: String) -> Result<String, ToolError> {
    ctx.emit_progress("starting the helper").await;
    ctx.report_step(StepEvent::new(format!("acp:{}:1", ctx.call_id()),
        StepKind::Command, "npm test", StepState::Running)).await;
    Ok("done".into())
}
```

`report_step` nests under the call's step unless `.under(id)` names another; ids are unique per run, so include the call id. A step left open on return is closed by whoever shows the tree. These replace the old `Custom` events `tool_start`/`tool_end` and `Progress` (breaking, ADR 0007): `ok` is `completed`; `error` and `transient_error` are `failed`; `needs_input` and `waiting` are `waiting`. `adam-a2a-runtime` serves steps to clients that activated `steps/v1`, else as text lines. See also [busy model](../../../docs/reference/model-busy.md).
