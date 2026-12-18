# Errors

Each library defines its own error enum with `thiserror`. A variant says **what happened**; its `ErrorClass` (from
[`adam-error`](../../crates/adam-error/README.md)) says **what to do**. Retry loops, the A2A error a client sees and the exit
code decide from the class, never from a variant. Every enum implements `Classify`, and its test matches every variant
exhaustively, so a new variant forces a class decision.

- [Classes](errors/classes.md), [how a client sees them](errors/wire.md)
- [Where each class decision is made](errors/decisions.md) and [the exit code](errors/exit-code.md)
- [Retry](errors/retry.md)
- [A busy model](errors/busy-model.md)
- [Admission refusals](errors/admission-refusals.md)
- Rules for an error enum: [for agents](../../.agents/docs/reference/errors.md#rules-for-an-error-enum)

Other sections (variant to class, what the model is told, exit codes) are in
