# adam-model-anthropic

An `adam_model::ModelClient` for the **Anthropic Messages API**: `POST {base_url}{path}` (by default
`{base_url}/messages`), with streaming and tools, **stateless**, with the `thinking` blocks of a turn
and their signatures kept and sent back to the model that made them.

## Parts

- [Where it sits](docs/where-it-sits.md)
- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md)
- [What goes on the wire](docs/what-goes-on-the-wire.md), [more](docs/what-goes-on-the-wire-2.md), [more](docs/what-goes-on-the-wire-3.md), [more](docs/what-goes-on-the-wire-4.md), [more](docs/what-goes-on-the-wire-5.md), [more](docs/what-goes-on-the-wire-6.md)
- [Message Batches](docs/message-batches.md), [more](docs/message-batches-2.md)
- [Errors](docs/errors.md)
- [Facts the wire rests on](docs/facts-the-wire-rests-on.md), [more](docs/facts-the-wire-rests-on-2.md)
- [Tests](docs/tests.md)
