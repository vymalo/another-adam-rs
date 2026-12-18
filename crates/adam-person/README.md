# adam-person

Who a message was sent for, as the `identity/v1` A2A extension
(`https://agents.vymalo.com/a2a/extensions/identity/v1`) says it. The orchestrator puts a short-lived signed assertion
in each message. The agent checks it against keys the orchestrator publishes.

## Parts

- [Use](docs/use.md), [more](docs/use-2.md), [more](docs/use-3.md)
- [What it does not do](docs/what-it-does-not-do.md)
- [The assertion is held in memory, in one process](docs/the-assertion-is-held-in-memory-in-one-p.md)
- [Tests](docs/tests.md)
