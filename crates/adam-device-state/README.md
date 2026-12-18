# adam-device-state

The device-state port of adam-rs (ADR 0065, decision 8): the four readings a host pushes about its own
machine, and the in-process fake they are tested with. Pure: no platform API, no I/O, no wall clock.

| Item | Purpose |
|---|---|
| `DeviceState` / `DynDeviceState` | the port, `readings() -> DeviceReadings` (one call, so a decision sees one moment); `Arc<dyn DeviceState>` is what an engine is given |
| `DeviceReadings` | `power`, `thermal`, `network`, `memory_pressure`. `NOMINAL`: mains, cool, unmetered, memory normal |
| `Power` | `OnMains` or `OnBattery { percent, low_power }`; `is_low(threshold)` is below it or in low-power mode |
| `Thermal` | `Nominal`, `Fair`, `Serious`, `Critical`; `is_hot()` is the last two |
| `Network` | `Unmetered`, `Metered`, `Offline` |
| `MemoryPressure` | `Normal`, `Warn`, `Critical` |
| `FakeDevice` | the double: `new(readings)`, `set(readings)`, one setter per reading.; readings are an `adam_cell::Cell` (ADR 0101), so `Debug` omits them |

The names are the ADR's, verbatim; the four enums are `#[non_exhaustive]`.

Reading the real hardware needs the host's platform calls (a later slice). The rules that lower the live budget are `adam_budget::DeviceRules`, applied by
`Engine::set_device_state`. A host that pushes nothing reads as `NOMINAL`.


Tests: `cargo test -p adam-device-state` runs
[`device_state_conformance!`](../adam-device-state-testkit/README.md) against `FakeDevice`, plus: a push changes
one reading only, a push on one thread is read on another, and the predicates `DeviceRules` reads.
