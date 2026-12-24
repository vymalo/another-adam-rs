# Testing

Run `cargo test --workspace` with the compose databases up, or with none: a suite skips when its variable is unset.
CI never passes by skipping.

* [Run the tests](testing/run-the-tests.md)
* [The stronger tests](testing/the-stronger-tests.md): property, race, budget and fault suites
* [What the store suite covers](testing/what-the-store-suite-covers.md)
* [Adding a backend](testing/adding-a-backend.md)
* [The live probe](testing/live-probe.md)
* [Write a scenario](testing/write-a-scenario.md): Gherkin tests, one nextest test each
* [The store load test](testing/store-load.md): what limits the PostgreSQL store
* [Other checks](testing/other-checks.md) and [image smoke tests](testing/image-smoke-tests.md)
