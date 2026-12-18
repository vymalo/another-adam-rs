# Decisions: models

Wires, credentials, profiles and signed requests. The text of each ADR is private to the maintainers; see the [index](../09-architecture-decisions.md).

| ADR | Title |
|---|---|
| 0058 | The model's credentials come from a provider, asked for each call |
| 0063 | A reasoning effort is one setting, per model, configurable end to end |
| 0064 | Model profiles: the output cap, the extra body and presets follow the model |
| 0067 | A model call through an injector names its run, holds no key, and a refusal parks the run |
| 0077 | A model call carries the prompt statement and the person's envelope |
| 0086 | A run signs its model requests with a certificate |
| 0088 | The context window follows the model, and the history budget is 200,000 tokens |
| 0097 | Adam speaks three model wires, the Responses API by default, and a switch of model or gateway says what it costs |
| 0098 | A model call has an urgency, and each provider declares which urgencies it can serve |
