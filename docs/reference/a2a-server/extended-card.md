# The extended card and the document

`GetExtendedAgentCard` returns the public card plus what the agent adds for authenticated callers. In an agent folder,
`card.extended` has a `description` (replaces the public one) and `skills` (added; a public skill's id replaces it). In
code, `AgentCardConfig::with_extended_card` can add extensions too; an extension only the extended card declares can be
activated by an authenticated caller.

It needs bearer authentication. An anonymous server has none: the card says `extendedAgentCard: false` and the method
answers `UnsupportedOperation`. Put nothing in it you would not give every token holder.

## The document, as a file

[`docs/api/a2a-server.openapi.json`](../../api/a2a-server.openapi.json) is the committed OpenAPI document, so a site can
render it without a server: [A2A server API](../../api/a2a-server.md). It is built from one fixed default card (bearer
required; push and extended card off), so it changes only with the server's code. How it is held equal to the code and
rewritten: [for agents](../../../.agents/docs/reference/a2a-server.md#the-committed-document).
