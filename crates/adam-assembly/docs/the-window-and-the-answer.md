# The window and the answer

The output cap of a model with a known window is what the window leaves after a margin and the agent's history: the margin is `min(20,000, window / 4)` (`adam_llm_agent::window_margin`, the one compaction's budget uses too) and the history at most half the window, so a window of 4,096 tokens or more leaves an answer of at least a quarter of itself (a 32,768-token window leaves 8,192). A window that leaves under 1,024 tokens (below 4,093) is refused at `model`, naming the numbers (`Error::WindowTooSmall`), never served as answers of one token. A model a message may pick or a fallback is judged the same: a pick that leaves no answer is not offered.

## Errors
