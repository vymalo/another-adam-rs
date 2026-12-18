# Testing

Run `cargo test --workspace` with the compose databases up, or with none: a suite skips when its variable is unset.
CI never passes by skipping.

* [Run the tests](testing/run-the-tests.md)
* [The stronger tests](testing/the-stronger-tests.md): property, race, budget and fault suites
* [What the store suite covers](testing/what-the-store-suite-covers.md)
* [Adding a backend](testing/adding-a-backend.md)
* [The live probe](testing/live-probe.md)
* [Other checks](testing/other-checks.md) and [image smoke tests](testing/image-smoke-tests.md)

Two sections left this page on 2026-12-03: the commands CI runs and the end-to-end scenarios. Read them in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/testing.md).
