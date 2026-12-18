# Schedules (schedules/v1)

`with_schedules(Schedules::new(runtime, agent, OwnedLimits))` serves it; the card must list `ExtensionConfig::schedules(&schedules.info())`. Register `adam_schedule::SchedulerAgent::new(agent)` with the runtime.

A message with `metadata[URI] = {"op": "create" | "list" | "pause" | "resume" | "delete", ...}` starts no run: the answer is a `completed` task (not stored) with a `schedules` artifact. A call the backend cannot honour (setting off, not activated, anonymous) is `InvalidParams`, never a message to the agent.

The person gate reads a call as it reads a message, before any write: `required` with no valid assertion is `invalid params`; `optional` verifies a present one; `off` reads nothing. `create` records the facts in `Owner.person`; each firing carries them as `CONTEXT_VERIFIED_PERSON`. `list`, `pause`, `resume`, `delete` skip other people's schedules ([details](../../../docs/reference/schedules-v1.md)). Tests: `tests/schedules.rs`.


