# Embed: model profiles and reasoning level

Part of [what the host gives](what-the-host-gives.md).

**Model profiles** (`ModelProfiles`, `EngineBuilder::models`; ADR 0063, 0064): none by default. An agent whose file
sets `reasoning_effort` or `model_preset` is then refused at `start` (fail closed). With profiles, the folder's keys,
the preset and the profile resolve each agent's effort and output cap per model.

**Reasoning level** (`ReasoningEffort`, `EngineBuilder::reasoning_effort`): nothing is sent unless the folder, the
preset or the profile sets one.

* Precedence: the folder's own `reasoning_effort`, then the builder's, then the agent's `model_preset` and the profile.
* A level the root model's profile does not take is refused at `start` (`Agent`, `Invalid`) when the root's file sets
  none. A file's own level is validated instead.
* A message's own level is `Say::with_reasoning_effort`, written under `vymalo.reasoningEffort` and held until a later
  message asks for another. It must be in the profile of the run's model: the one the message names, else the
  conversation's, else the agent's. Any other is refused with `Invalid`, and nothing is written.
* A message that names a model and no level clears the level. A message to a child session takes none.
