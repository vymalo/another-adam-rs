# adam-schedule

The schedules of an adam-rs agent folder (ADR 0060):
when each one is due, and the ids and conversations of the runs it fires. `adam-agent-fs` reads and checks
`schedules/<name>.md`; this crate evaluates them, without a clock or a store (every function takes the instants it
needs), and runs them: the `adam.schedule` agent, and `reconcile`, which reads the store and the runtime's clock.

## Parts

- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md), [more](docs/api-at-a-glance-3.md)
- [The scheduler](docs/the-scheduler.md), [more](docs/the-scheduler-2.md), [more](docs/the-scheduler-3.md), [more](docs/the-scheduler-4.md), [more](docs/the-scheduler-5.md)
- [Schedules a caller made (`schedules/v1`)](docs/schedules-a-caller-made-schedulesv1.md), [more](docs/schedules-a-caller-made-schedulesv1-2.md), [more](docs/schedules-a-caller-made-schedulesv1-3.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-schedule/README.md).
