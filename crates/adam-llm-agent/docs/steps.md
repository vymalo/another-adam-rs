# Steps

Every tool call is a step (`RunEvent::Step`, vocabulary of `steps/v1`; ADR 0007). The agent reports `tool:<call id>` as `running` before the tool runs, then:

| State | When |
|---|---|
| `completed` | the tool answered |
| `failed` | error result, `Permanent` error, unknown tool, arguments not JSON, or a `Transient` failure the run retries |
| `waiting` | `NeedsInput`, or the run parked on a child run or remote task; it ends when the answer arrives |

`detail` never holds a tool's result. Arguments and result have members of their own (ADR 0011): `running` carries `input`; the closing report carries `output` (`{text, truncated?, bytes?, error?}`).

```rust
let agent = LlmAgent::builder("assistant", model, "alias")
    .step_io(StepIo::default().redact(move |text| redactor.scrub(text)))
    .tool(my_tool)
    .build();
```

Redaction runs first on every string and key, so a cut cannot leave half a secret. Then the bounds apply: 4 KiB input, 8 KiB output (head and tail kept); `input_max` and `output_max` only lower them. The default sends both with no redactor, so **an agent that holds secrets sets one**. `StepIo::off()` sends neither. The model is told the uncut text.
