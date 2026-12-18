# adam-device-state-testkit

The conformance suite of [`adam_device_state::DeviceState`](../adam-device-state/README.md), as the
`device_state_conformance!` macro. Not published. The macro writes one `#[test]` per case into a
`mod device_state_conformance` of the calling crate (ADR 0065, decision 8). The cases are synchronous.

```rust
fn make(plan: &Plan) -> DynDeviceState { Arc::new(FakeDevice::new(plan.readings)) }
adam_device_state_testkit::device_state_conformance!(crate::make);
```

`$make` is a path to a `fn(&Plan) -> DynDeviceState` (`crate::make` in `tests/`).

| Case | Proves |
|---|---|
| `reports_the_pushed_readings` | the four pushed readings come back field by field |
| `every_named_reading_is_reported` | every value ADR 0065 names, in every combination, is reported faithfully: a dropped field or a value mapped onto its neighbour fails |
| `reading_twice_agrees` | an unchanged device reads the same again, so a rotating value fails |
| `another_thread_reads_the_same` | the port is `Send + Sync` |

`Plan::new(readings)`; `Plan::default()` is `NOMINAL`; `Plan::every()` is the cross product the second case
walks. `Plan` is `#[non_exhaustive]`. The cases are public functions, so an implementation can call one with its
own plan (`every_named_reading_is_reported(make)` takes the factory). The suite has no tests of its own: run
`cargo test -p adam-device-state`.
