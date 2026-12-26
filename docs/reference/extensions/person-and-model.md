# Extensions: person and model

Contract links are `https://vymalo.github.io/another-agentic-system/api/<name>`. [Back](../extensions.md).

| Extension | URI | Listed (both agents) | Served | Contract |
|---|---|---|---|---|
| Identity | `https://agents.vymalo.com/a2a/extensions/identity/v1` | when `PERSON_MODE` is `optional` or `required` (off by default); `params`: `claims`, and `required: true` when required | yes, see [identity](identity.md); the repository-access check is not built | `person-v1`; ADR 0072 |
| Reasoning | `https://agents.vymalo.com/a2a/extensions/reasoning/v1` | when the deployment profiles the model (`MODEL_ALIASES_FILE`) and it takes a level, or when a `model-pick/v1` model takes one (then `efforts` is `[]`; a message that picks it names one of its levels) | yes: a named level reaches every model call; the echo on the task is not built | none; see `model-pick-v1`; ADR 0063 |
| Model pick | `https://agents.vymalo.com/a2a/extensions/model-pick/v1` | when the deployment offers a model besides the agent's own; the card names `params.defaultModel` and each model's `efforts`, `defaultEfforts` when profiled | yes: a pick, and an effort read against the picked model's levels | `model-pick-v1` |
| Prompt statement | `https://agents.vymalo.com/a2a/extensions/prompt-statement/v1` | with `MODEL_AUTH=injector` or `leaf`; `params`: `pledge: true` | yes, see [prompt statement](prompt-statement.md) | none yet; ADR 0077, amended 2026-12-03 |
