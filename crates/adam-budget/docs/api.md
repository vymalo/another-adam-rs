# More of the budget API

| Item | Purpose |
|---|---|
| `Ratio` | ten-thousandths, no `f64`: `Ratio::HALF`; `apply_u64`, `apply_u32` |
| `DiskReserve` | fixed bytes or a ratio of the disk |
| `Ask` | the pool, conversation, units, estimated tokens of a model call, and how long it may wait (zero refuses at once) |
| `Usage`, `PoolUsage`, `TokenUsage` | what is held now per pool: limit, held, waiting. Names no person, conversation or run |
| `DeviceRules`, `Constraint`, `LOW_BATTERY_PERCENT` | the fixed table of ADR 0065 decision 8: `constraint(&DeviceReadings)` gives `max_runs` (never below one), `hold_new_steps`, `no_background_commands`, `ask_before_large_fetch`. Switches `low_battery`, `hot`, `metered`, all on; `DeviceRules::OFF` |
| `Throttled<A>` | lowers `A` by live `DynDeviceState` readings per ask: low battery makes `Runs` asks wait for admitted runs; a hot device makes `ModelCalls` and `ToolCalls` wait, then `Busy`. The last two constraints are computed but **not enforced** (an `Ask` does not say what a process is). `set_rules` swaps live. |

## Sizes

`parse_bytes("2GB")` (binary units), `parse_millicores("1.5")` or `("500m")`, `default_command_memory(ram)`
(a quarter of RAM, at most 8 GB; 2 GB if unknown) and `default_command_cpu(cores)` (half, at least one) read and
default `COMMAND_MEMORY_MAX` and `COMMAND_CPU_MAX`. RAM and cores are arguments, so the crate stays I/O-free.
`Budget::command_memory` and `command_cpu` bound **one command**; the pool is `Pool::Processes`.
