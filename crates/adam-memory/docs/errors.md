# Errors

An L2 lesson's own text (its root cause, remedy, rationale and anchors) may not name any of those
shapes **whatever its audience** (decision 5). The audience is a key, validated and bounded, never
scrubbed: `recall`, `retire` and `forget` look it up by the same text, so a scrub would break the lookup. The
provenance labels are scrubbed and bounded; nothing looks them up, so they may name a tool or a
model.

`adam-memory` does **not** depend on `adam-llm-agent`: `adam-llm-agent` will depend on this crate
(the `si_recall`/`si_record` tools), and a dependency back would be a cycle. The marker is a
constant here, and a test in `adam-llm-agent` asserts it equals `adam_llm_agent::REDACTED_MARKER`,
so the two cannot drift.

## Errors
