# Deploy the coder: values for model tuning

Part of [deploy the coder](../deploy-the-coder.md). The chart README has every value.

| Value | Decision |
|---|---|
| `config.modelContextWindow` | context window in tokens (`DEFAULT_MODEL_CONTEXT_WINDOW`). Each call asks for no more than the window less 20,000 and the kept history (ADR 0064). A profile's `contextWindow` wins (ADR 0088) |
| `config.modelProfiles` | per-model profiles (ADR 0063, 0064) as one JSON file (`MODEL_ALIASES_FILE`). A bad file stops the coder (exit 78). [Chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#model-profiles) |
| `config.modelUrgency*`, `modelBackgroundWindow`, `modelBatch`, `modelServiceTier`, `modelTierBudget*`, `modelJobMaxWait`, `modelPeakHours`, `modelProvider` | what a call may wait for, and cheaper provider modes (ADR 0098; [gateway](../../reference/environment/02-the-model-gateway.md)). Workers only; empty means nothing rendered. The chart refuses what the binary refuses |
| pictures | no chart key: put `MODEL_INPUT_MODALITIES=text,image` and the `MODEL_IMAGE_*` limits in `config.extraEnv` ([the coder](../../reference/coder-agent.md#images)) |
