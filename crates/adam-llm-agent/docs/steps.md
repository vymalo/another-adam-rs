# adam-llm-agent: steps

Every tool call is a **step** (`RunEvent::Step`, the vocabulary of `steps/v1`; ADR 0007). The agent reports `tool:<call id>` as `running`, then:

- `completed`;
- `failed`: an error result, a `Permanent` error, an unknown tool, arguments that are not JSON, or a `Transient` failure the run retries;
- `waiting`: the tool asked the person (`NeedsInput`), or the run parked on a child run or remote task. It ends when the answer arrives.

`detail` never holds a tool's result. Arguments and result have members of their own (ADR 0011): `running` carries `input`, the closing report carries `output` (`{text, truncated?, bytes?, error?}`). A screen shows "params, then output".

`adam-a2a-runtime` serves steps to a client that activated `steps/v1`, else as text lines. See also [busy model](../../../docs/reference/model-busy.md).

## What the observer sees

`StepIo` redacts first, on every string and key, so a cut cannot leave half a secret. Then it applies bounds: 4 KiB of input, 8 KiB of output keeping head and tail. `input_max` and `output_max` only lower them. The model's own copy is untouched.

The default has **no redactor**, so an agent that holds secrets sets one. `StepIo::off()` sends neither.

```rust
LlmAgent::builder("assistant", model, "alias")
    .step_io(StepIo::default().redact(move |t| redactor.scrub(t)))
    .tool(my_tool)
    .build();
```

How a call is drawn: [step style](step-style.md).
