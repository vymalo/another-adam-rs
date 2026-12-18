# The bench: hidden outputs, the figures and their limits

Part of [hidden outputs](numbers-hidden-outputs.md).

`read_output` calls come from the `read_output` entries of `toolNames` (`adam_llm_agent::kept::READ_OUTPUT`). Input tokens are `usage.input` (cached included) of every settled call, child sessions too. A settled call without usage adds nothing, so the sum is then a lower bound.

What the ledger cannot say:

* **Whose output a `read_output` call read.** The meter keeps a tool call's name, never its arguments. Decision 5 is per tool, so it needs one series per tool's default.
* **The tokens a hidden output saved.** Input tokens per task also move with the coder's other changes and the model's variance.
* **More than 64 tool names in one answer.** The meter keeps the first 64.
