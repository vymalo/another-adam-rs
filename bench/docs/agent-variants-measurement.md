# The bench: reasoning arms and per-call records

Part of [agent variants](agent-variants.md).

**Reasoning arms.** An arm's fragment wins over what an agent sends, so both drivers get the same setting. At the owner's gateway (*verified 2026-11-20* by direct calls) a request **without** `reasoning_effort` does not reason. `low` and `max` are both accepted. `max` used more reasoning tokens than `low` on one question (about 920 against 550 to 800). The meter records per call the setting it sent (`effort`) and the agent's own (`askedEffort`).

**Per call**, the meter's pending record also has the request size (`bytes`) and the tools offered (`tools`). It has a hash of the system prompt (`prompt`), never the text. The fold turns the hashes into **child sessions**: consecutive calls whose prompt differs from the attempt's first call are a subagent's. The report counts sessions, calls and time per cell.
