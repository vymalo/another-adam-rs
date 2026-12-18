# Where it sits

The **testkit** of the model port in [`adam-model`](../../adam-model/README.md)
(ADR 0097,
slice W0; rule 2 of the agent guide: infrastructure is a trait with a testkit). A wire crate lists
it as a dev-dependency, says what its provider's answers look like, and gets the cases, so "passes
the testkit" means "does what the agent loop relies on", whatever the dialect. Today
[`adam-model-openai`](../../adam-model-openai/README.md) and
[`adam-model-responses`](../../adam-model-responses/README.md) and
[`adam-model-anthropic`](../../adam-model-anthropic/README.md) run it (`tests/conformance.rs`).

## API at a glance
