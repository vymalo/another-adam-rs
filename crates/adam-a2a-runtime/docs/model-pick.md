# Model pick and effort

A message that activates both names a model and an effort. The effort is read against the levels the card lists for the **picked** model (`efforts` beside its choice, from its profile's `reasoningEfforts`), because the picked model answers. A pick whose model lists no level keeps the agent's own. The agent's own model is on the card as `params.defaultModel`; it is not a pick, and naming it is still `model_not_offered`. Test: `tests/model_pick.rs`.
