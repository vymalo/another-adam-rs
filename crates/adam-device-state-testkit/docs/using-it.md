# Using it

ADR 0065
decision 8 names the four readings and their values; each case is a function of this crate,
documented where it lives, and the macro writes one `#[test]` per case into a
`mod device_state_conformance` of the crate that calls it, so the suite is compiled once and every
implementation runs the same code. The cases are synchronous: no runtime is needed.

## Using it

```rust
use std::sync::Arc;

use adam_device_state::{DynDeviceState, FakeDevice};
use adam_device_state_testkit::Plan;

fn make(plan: &Plan) -> DynDeviceState {
    // `FakeDevice` here; a host's own reader elsewhere.
    Arc::new(FakeDevice::new(plan.readings))
}

adam_device_state_testkit::device_state_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynDeviceState`. In a file under `tests/`, that is `crate::make`;
keep the function out of the generated module.
