# adam-model-responses

An `adam_model::ModelClient` for the OpenAI **Responses API**: `POST {base_url}/responses`, with
streaming and function tools, **chained** (`store: true`, `previous_response_id`), with the
encrypted reasoning of a turn kept and sent back to the model that made it.

## Parts

- [Where it sits](docs/where-it-sits.md)
- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md), [more](docs/api-at-a-glance-3.md)
- [What goes on the wire](docs/what-goes-on-the-wire.md), [more](docs/what-goes-on-the-wire-2.md)
- [Chained conversations](docs/chained-conversations.md), [more](docs/chained-conversations-2.md)
- [Background mode (ADR 0098, slice D2)](docs/background-mode-adr-0098-slice-d2.md), [more](docs/background-mode-adr-0098-slice-d2-2.md), [more](docs/background-mode-adr-0098-slice-d2-3.md), [more](docs/background-mode-adr-0098-slice-d2-4.md), [more](docs/background-mode-adr-0098-slice-d2-5.md)
- [Batch, one run per batch (ADR 0098, slice D4)](docs/batch-one-run-per-batch-adr-0098-slice-d.md), [more](docs/batch-one-run-per-batch-adr-0098-slice-d-2.md)
- [Mixed batches (ADR 0098, slice D11)](docs/mixed-batches-adr-0098-slice-d11.md)
- [Facts about the API](docs/facts-about-the-api.md), [more](docs/facts-about-the-api-2.md)
- [Journal size, Tests](docs/journal-size.md), [more](docs/journal-size-2.md), [more](docs/journal-size-3.md)
