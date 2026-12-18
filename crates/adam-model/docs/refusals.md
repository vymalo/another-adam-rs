# Refusals

guessed one (ANR-623).

`ModelRequest::reasoning_effort` carries the level a call asks for (ADR 0063); the agent loop sets it
from the run's protected context key `vymalo.reasoningEffort`, else the agent's default. The
OpenAI-compatible client sends it through the model profile's `reasoningWire`, after the extra body,
which it wins over where the two would duplicate a member (`crates/adam-model-openai/README.md`,
*Reasoning effort*); a model with no profile or no wire sends nothing. The profile's `extra_body` is
ADR 0064 slice 3.

## Refusals
