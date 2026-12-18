# adam-model: per-model profiles

`MODEL_ALIASES_FILE` (ADR 0063, 0064, 0088) declares per model its reasoning levels and wire, output cap, context window and extra request members. The types live here. `adam-service`'s `ModelConfig` reads the file.

| Item | What |
|---|---|
| `ReasoningEffort` | `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`. Closed, lowest first. `none` is a real level. **Absent** sends nothing |
| `ReasoningWire` | `ReasoningEffort` (`reasoning_effort`, the only one verified on the gateway), `ReasoningObject` (`reasoning.effort`), `ThinkingBudget` (`thinking.budget_tokens`) |
| `TemperatureRange` | the inclusive range a model accepts, within 0.0 to 2.0. Without one, no session temperature |
| `ModelProfile` | camelCase, unknown members ignored: the reasoning fields, `temperature`, `max_output_tokens` and `_limit`, `context_window`, `additional_tools`, `extra_body`, `preset`, `fallback` (the model a run continues on when this one is locked), `endpoint` (a deployment **label**: never a provider, host, URL or key) |
| `Preset`, `ModelProfiles` | a named bundle, and the document. `ModelProfiles::parse_json` lists every problem by profile and key. **Any problem refuses the file whole.** [Refusals](profile-rules.md) |
| `resolve_context_window` | the profile's `contextWindow`, else the window configured for the alias, else `None` (ADR 0088) |

Defaults and how the level is sent: [defaults](profile-defaults.md).
