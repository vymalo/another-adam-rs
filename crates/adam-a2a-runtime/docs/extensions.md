# Extensions in the backend

Each entry and its refusals: [Extensions](../../../docs/reference/extensions.md). Identity: [identity](identity.md).

## Resources (`resources/v1`)

`with_resources(Resources::new(source, subjects))` serves it (ADR 0117); the card lists `ExtensionConfig::resources`. A
subscriber whose caller activated the URI and whose subject is in `subjects` is sent a `working` update with no message and
`metadata[URI] = {"pools": {"modelCalls": {"limit": 2|null, "inUse": 1, "waiting": 0}, ..}, "tokens"?: {..}}`: one when its
stream starts, then one per 2 s from a timer of the stream, so an idle task is reported too. `resources_report` is the one
mapping from `adam_budget::Usage`; `admission_usage` is the source over a process's `Admission`. A source that fails or panics skips that report only; a full queue drops it. Any other
caller is sent nothing and told nothing. Tests: `tests/resources.rs`.

## Schedules (`schedules/v1`)

`with_schedules(Schedules::new(runtime, agent, OwnedLimits))` serves it; the card lists
`ExtensionConfig::schedules`. A message with `metadata[URI] = {"op": "create"|"list"|"pause"|"resume"|"delete", ..}`
starts no run: the answer is a `completed` task with a `schedules` artifact. An op that cannot be honoured
is `InvalidParams`. Register `adam_schedule::SchedulerAgent::new(agent)`. The person gate applies as
to a message, and `create` records the facts in `Owner.person`
([details](../../../docs/reference/schedules-v1.md)). Tests: `tests/schedules.rs`.

## Memory (`memory/v1`)

`with_memory(MemoryPages::new(catalog))` serves an `adam_memory::MemoryCatalog`; the card lists `ExtensionConfig::memory`. A
message with `metadata[URI] = {"op": "places"|"list"|"forget"|"forgetAll", ..}` starts no run: the answer is a `completed` task
with a `memory` artifact. The reader is the person the gate verified for that message, so without `with_person_gate` every
call is refused. `context_of_conversation` turns a stored conversation id into the client's context id, for
`StoreCatalog::open_as`. The calls and refusals: [the entry](../../../docs/reference/extensions/memory.md). Tests:
`tests/memory.rs`, which runs `catalog_conformance!` over the wire.

## Model and effort (`model-pick/v1`, `reasoning/v1`)

An effort is read against the levels the card lists for the **picked** model. A pick whose model lists
none keeps the agent's levels. The agent's own model, `params.defaultModel`, is not a pick: naming it is
`model_not_offered`.

A pick named `own.` plus a well-formed name (`a-z`, `0-9`, `.`, `_`, `-`, at most 64 bytes in all)
is a person's own model: it is accepted without being in the card, never listed, and sent to the gateway
unchanged, which decides whether it is the caller's. The loop calls it as named with the agent's own limits.

## Prompt statement (`prompt-statement/v1`)

Metadata `{"user": <envelope>, "binding": <preimage>}` (both required; the old `statement` shape is
refused, ADR 0104). The run keeps the pair, a newer one replaces it, and each model call sends
`Prompt-User-Signature` and `Prompt-Binding`. An optional `pledge`, the statement of a project's owner who pays,
belongs to its pair and goes as `Project-Pledge`. Tests: `tests/prompt_statement.rs`.
