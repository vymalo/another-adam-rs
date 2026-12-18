# Tests

`cargo test -p adam-host --all-features` runs the unit tests and one doc test. The supervisor
tests run on tokio's paused clock, so the drain and grace bounds are exact and instant:

* `Role`: round-trip of every value, trimmed and case-insensitive input, exact names only,
  `from_optional` for `None`, blank and unknown input, the `runs_*` truth table, the clap names
  and a parsed flag (feature `clap`), and kebab-case serde (feature `serde`).
* Supervisor: role gating, `NothingToRun`, control plane stopped before workers, drain and grace
  bounds (abort, and `None` waits), an error reported by name, a panic, `EndedEarly`, first
  failure wins, and `Health` flips.
* The class table of `HostError` and `ParseRoleError`, as an exhaustive `match`.

* `Placement`: the same set as `Role` (round-trip, trimmed and case-insensitive input, exact
  names only, `from_optional`, the clap names and flag, kebab-case serde), and the truth table of
  `pins_runs` and `needs_workspace`.

`cargo test -p adam-host --no-default-features` runs the `Role` and `Placement` tests alone.
