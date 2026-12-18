# Chained responses: what a request sends and what recovers it

For embedders and gateway operators. The Responses wire of [`adam-model-responses`](../../crates/adam-model-responses/README.md)
keeps each response at the provider and chains the next request to it. So a turn sends what is new, not the whole history
(owner's decision, 2026-12-05). The agent's side: [the agent page](../../.agents/docs/reference/chained-responses.md).

- [What a request sends](chained-responses/request.md)
- [When the provider forgot or stores nothing](chained-responses/recovery.md), [or ignores the id](chained-responses/ignored-id.md)
- [Signed prompts, what is not chained, savings](chained-responses/notes.md)
