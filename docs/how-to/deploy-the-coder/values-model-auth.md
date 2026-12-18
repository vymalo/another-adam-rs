# Deploy the coder: values for model auth

Part of [deploy the coder](../deploy-the-coder.md). The chart README has every value.

| Value | Decision |
|---|---|
| `config.modelBaseUrl`, `config.model` | the gateway and the model alias (`coder`). `config.opencodeModel` is gone (ADR 0038) |
| `config.modelAuth` | `key`, `device`, `leaf` or `injector`; empty means `leaf` when `leaf.enabled`, else `key`. `device` needs `MODEL_OAUTH_ISSUER` and `MODEL_OAUTH_CLIENT_ID` in `config.extraEnv`. `injector` (ADR 0067): no key, calls name the run in `X-Run-Id`, `MODEL_OAUTH_*` is refused, the base URL must be the injector, and `externalSecrets.properties.modelApiKey` is empty. [Chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#model-authentication) |
| `leaf.enabled`, `leaf.issuerUrl`, `leaf.audience` | the pod's own signing leaf (ADR 0109), off by default; `issuerUrl` is required when on |
| `config.modelExtraBody`, `config.modelEchoReasoning` | make a model emit its reasoning |
