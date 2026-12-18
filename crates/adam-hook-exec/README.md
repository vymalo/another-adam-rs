# adam-hook-exec

The `adam-hooks/1` adapter (ADR 0050,
slice **P1**): a **program** on stdio, behind the `Plugin` trait. A compiled plugin is code in the
process; this crate is the other half of the owner's answer — *"both, and compiled first"* — so an
operator can add a policy without a build.

## Parts

- [The API](docs/the-api.md), [more](docs/the-api-2.md)
- [The rules](docs/the-rules.md), [more](docs/the-rules-2.md)
- [Tests](docs/tests.md), [more](docs/tests-2.md), [more](docs/tests-3.md)
