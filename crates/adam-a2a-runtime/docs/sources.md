# Sources of an answer

A completed task whose output names [sources](../../adam-llm-agent/docs/sources.md) has an artifact with the id and name
`sources`. Its data is the contract's (`steps-v1`, artifacts):

```json
{"messageId": "<id of the answer's message>", "sources": [{"url": "https://…", "title": "…", "snippet": "…"}]}
```

- **Only a client that activated `steps/v1` gets it**, on the stream and in `GetTask`. Any other client could take a data
  artifact for the answer itself.
- On the stream it comes once, before the `completed` status.
- `messageId` is the id of the status message that holds the answer.
- A failed or cancelled task has none.

Tests: `tests/sources.rs`.
