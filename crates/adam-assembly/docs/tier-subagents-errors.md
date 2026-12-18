# Access tier, the `general` subagent, the window

## Access tier (`access-tier/v1`, feature `sessions`)

`AccessTierSource::new(max)` is the tier a folder agent keeps to (ADR 0036). Add it once with `tool_source`:
every agent, subagents included, works under the tier its message names (context key `vymalo.accessTier`),
never above `max`; none named means `auto`. A call above the tier is refused with the reason and never runs.
`tier::needs`: writing file tools need `edits`; looking, reading and asking tools need `plan`; a
`<server>__<tool>` is `plan` if its name starts with a reading word, else `auto`; **an unknown tool needs
`auto`**; none needs `bypass`. Tests: `tier::tests`, `adam-engine`'s `tests/access_tier.rs`.

## The `general` subagent (ADR 0115)

A root that declares no subagent is bound with `GENERAL_SUBAGENT`, a copy of itself with its own context:
same tools, prompt, skills, model, limits and plugins, but no session tool and no memory. `session_targets`
names it. The manifest and digest are untouched. A root with subagents has exactly those. A tool named like a
session tool is `Error::SubagentToolClash`.

## The window and the answer

The output cap is what the window leaves after a margin, `min(20,000, window / 4)`, and the history (at most
half the window). A window under 4,093 tokens leaves under 1,024 and is refused at `model`
(`Error::WindowTooSmall`). A pick or a fallback is judged the same.
