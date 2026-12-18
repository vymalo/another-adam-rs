# The cases as functions

`reports_the_pushed_readings(device, plan)`, `reading_twice_agrees(device, plan)` and
`another_thread_reads_the_same(device, plan)` are public, so an implementation's own test file can
call one with a plan of its own beside the macro's defaults.
`every_named_reading_is_reported(make)` takes the factory, because each case builds a device for its
own plan.
## Tests

The suite has only its `Plan`'s own tests: the cases are the tests. `cargo test -p
adam-device-state` runs it against `FakeDevice`.
