# Tests

`cargo test -p adam-error` runs three unit tests: the class truth table (an exhaustive `match`
over `ErrorClass` against `is_retryable`, `is_permanent` and `should_alert`), `report` on a
three-level chain, and the `Classify` default methods.
