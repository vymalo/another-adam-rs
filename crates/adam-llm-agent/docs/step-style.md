# adam-llm-agent: step style

`Tool::step_style` returns `StepStyle { kind, label, icon }`. The default is kind `tool`, the tool name as label, no icon. **Give every tool a label**: `edit_file` is a name for the model, not a word for the person (ADR 0027). An MCP tool's `title` is its label.

A tool can say more while it runs:

```rust
#[tool(step = "subagent", label = "Hand to the helper", icon = "agent")]
async fn delegate(ctx: &ToolCtx, task: String) -> Result<String, ToolError> {
    ctx.emit_progress("starting the helper").await;
    ctx.report_step(StepEvent::new(format!("acp:{}:1", ctx.call_id()),
        StepKind::Command, "npm test", StepState::Running)).await;
    Ok("done".into())
}
```

- `report_step` puts the step under the call's own, unless `.under(id)` names another step the call reported.
- Ids must be unique in the run. Put the call id in them.
- A step the call leaves open is closed by whoever shows the tree.

These replace the `Custom` events `tool_start` and `tool_end` (a breaking change of the events, ADR 0007). Old `ok` is `completed`. `error` and `transient_error` are `failed`. `needs_input` and `waiting` are `waiting`.
