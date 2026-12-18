# adam-memory

The two memories of adam-rs. **L1** is the self-improvement memory next to the agent: the problems
it met, the attempts it made, and what it observed; its only adapter is a folder of plain files the
deployment gives the agent. **L2** is `Memory`: the lessons that held across L1 scopes, shared across
sessions and reached over the network, keyed within the adapter's configured scope by audience.

## Parts

- [Bounds](docs/bounds.md)
- [Forgetting](docs/forgetting.md), [more](docs/forgetting-2.md)
- [Scrubbing and refusal](docs/scrubbing-and-refusal.md), [more](docs/scrubbing-and-refusal-2.md)
- [Errors](docs/errors.md)
- [Environment, Tests](docs/environment.md), [more](docs/environment-2.md), [more](docs/environment-3.md)
- [Tests: the stronger suites (ADR 0095, T6)](docs/tests-the-stronger-suites-adr-0095-t6.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory/README.md).
