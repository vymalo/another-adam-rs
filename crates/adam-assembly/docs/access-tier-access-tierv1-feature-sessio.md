# Access tier (`access-tier/v1`, feature `sessions`)

`adam_assembly::AccessTierSource::new(max)` is the tier a folder agent keeps to (ADR 0036; the coder has its own, `adam_coder::TierSource`).
Add it once with `tool_source` and every agent of the assembly, subagents included, works under the tier its message names (the
context key `vymalo.accessTier`, put there by the A2A backend or by `adam-engine`'s `Say::with_tier`), never above `max`; a message
that names none works under `auto`. It offers no tool: a call to a tool above the tier is refused with the reason as the tool's
result and never runs (the tool stays in the request's array, ADR 0097). What a tool needs is `tier::needs`: the file tools that
write need `edits`, the tools that look, read or ask need `plan`, a server's tool (`<server>__<tool>`) is `plan` when its name starts
with a reading word and `auto` otherwise, and **any tool it does not know needs `auto`** (an unknown tool is never offered to a person
who asked only for a plan). No tool needs `bypass`. A new public module `tier` and type `AccessTierSource`, nothing changed for an
implementer. Tests: `tier::tests`, and `adam-engine`'s `tests/access_tier.rs` end to end.
