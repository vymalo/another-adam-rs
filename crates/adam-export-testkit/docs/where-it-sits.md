# Where it sits

The **testkit** of the exporter's ports, as [`adam-store-testkit`](../../adam-store-testkit/README.md)
is the `Store`'s. An adapter crate lists it as a dev-dependency and runs the same cases, so "passes
the testkit" means "the `Exporter` reads from it (or writes to it) like from every other". It is a
separate crate from `adam-export` to avoid a dev-dependency cycle, so the reference adapters
(`RuntimeSource` over the memory store, `JsonLines`) run the suites from this crate's own tests.
The decision is ADR 0087,
*Amended* for ports and adapters.

## API at a glance
