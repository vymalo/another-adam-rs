# What is in it

ADR 0065
decision 8, slice 5.

## What is in it

| Item | Purpose |
|---|---|
| `DeviceState` | The port: `fn readings(&self) -> DeviceReadings`. One call for the four readings, so the engine decides on one moment, not on four reads another thread may have changed between. `Send + Sync + 'static`. |
| `DynDeviceState` | `Arc<dyn DeviceState>`, what an engine is given. |
| `DeviceReadings` | The four readings together: `power`, `thermal`, `network`, `memory_pressure`. `DeviceReadings::NOMINAL` is on mains, cool, unmetered, memory normal. |
| `Power` | `OnMains` or `OnBattery { percent, low_power }`. `percent()`, `low_power()`, `is_charging()`, `is_low(threshold)` (on battery below the threshold, or in low-power mode). |
| `Thermal` | `Nominal`, `Fair`, `Serious`, `Critical`; `is_hot()` is `Serious` or `Critical`. |
| `Network` | `Unmetered`, `Metered`, `Offline`; `is_metered()`, `is_offline()`. |
| `MemoryPressure` | `Normal`, `Warn`, `Critical`; `is_critical()`. |
| `FakeDevice` | The in-process double: `new(readings)`, `set(readings)` and one setter per reading. It is the reference of the conformance suite. Its readings are an `adam_cell::Cell` (ADR 0101), so its `Debug` does not print them: read `readings()`. |
