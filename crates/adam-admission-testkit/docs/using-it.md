# Using it

ADR 0065
decision 3 says what an admission must prove. Each case is a function of this crate, documented
where it lives; the macro writes one `#[tokio::test]` per case into a `mod admission_conformance`
of the crate that calls it, so the suite is compiled once and every implementation runs the same
code.

## Using it

```rust
use std::sync::Arc;

use adam_admission_testkit::Plan;
use adam_budget::DynAdmission;

fn make(plan: &Plan) -> DynAdmission {
    // `LocalAdmission` here; an admission of your own elsewhere.
    Arc::new(adam_admission_local::LocalAdmission::new(plan.budget()))
}

adam_admission_testkit::admission_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynAdmission` ([`adam_budget::DynAdmission`]). In a file under
`tests/`, that is `crate::make`; keep the function out of the generated module. The calling crate
needs `tokio` with the features `macros`, `rt-multi-thread` and `time`, because the macro names
`#[tokio::test(flavor = "multi_thread")]`.
