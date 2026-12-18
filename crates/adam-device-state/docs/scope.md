# Scope

The value names and the two fields of `Power` (`percent`, `low_power`) are the ADR's, verbatim. The
four enums are `#[non_exhaustive]`, like every closed value a hosting platform may extend.

```rust
use std::sync::Arc;

use adam_device_state::{DeviceReadings, DeviceState, DynDeviceState, FakeDevice, Power};

let device = Arc::new(FakeDevice::new(DeviceReadings::NOMINAL));
device.set_power(Power::on_battery(12, false));
let state: DynDeviceState = device;
assert!(state.readings().power.is_low(20));
```

## Scope

The crate is pure: no platform API, no I/O, no clock of the wall. Reading the real battery, thermal
state, link cost or memory pressure needs the host's own platform calls and is a later slice;
`FakeDevice` is the device a test, and a host with no reader, uses. The rule table that lowers the
live budget by these readings is `adam_budget::DeviceRules`, and `Engine::set_device_state` applies it.

A server has no device state: it sets its own ceiling (ADR 0065 decision 1). A host that pushes
nothing reads as `DeviceReadings::NOMINAL`, so nothing is held back on a machine that cannot say.
