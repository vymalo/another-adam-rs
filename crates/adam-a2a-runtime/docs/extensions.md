# Extensions in the backend

Each entry and its refusals: [Extensions](../../../docs/reference/extensions.md). Identity: [identity](identity.md).

## Schedules (`schedules/v1`)

`with_schedules(Schedules::new(runtime, agent, OwnedLimits))` serves it; the card lists
`ExtensionConfig::schedules`. A message with `metadata[URI] = {"op": "create"|"list"|"pause"|"resume"|"delete", ..}`
starts no run: the answer is a `completed` task with a `schedules` artifact. An op that cannot be honoured
is `InvalidParams`. Register `adam_schedule::SchedulerAgent::new(agent)`. The person gate applies as
to a message, and `create` records the facts in `Owner.person`
([details](../../../docs/reference/schedules-v1.md)). Tests: `tests/schedules.rs`.

## Model and effort (`model-pick/v1`, `reasoning/v1`)

An effort is read against the levels the card lists for the **picked** model. A pick whose model lists
none keeps the agent's levels. The agent's own model, `params.defaultModel`, is not a pick: naming it is
`model_not_offered`.

## Prompt statement (`prompt-statement/v1`)

Metadata `{"user": <envelope>, "binding": <preimage>}` (both required; the old `statement` shape is
refused, ADR 0104). The run keeps the pair, a newer one replaces it, and each model call sends
`Prompt-User-Signature` and `Prompt-Binding`. Tests: `tests/prompt_statement.rs`.
