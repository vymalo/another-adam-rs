# adam-env-kubernetes

A run's processes in a Kubernetes pod of its own: the cluster-backed
[`Environment`](../adam-workspace/docs/where-a-runs-processes-run-the-environme.md#where-a-runs-processes-run-the-environment-port) of `adam-workspace`.
The decision, the facts it rests on, and the lifecycle of a run pod are
ADR 0019; what a run pod can see of the
volume is ADR 0041 (proposed).

## Parts

- [Where it sits](docs/where-it-sits.md), [more](docs/where-it-sits-2.md)
- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md), [more](docs/api-at-a-glance-3.md), [more](docs/api-at-a-glance-4.md), [more](docs/api-at-a-glance-5.md), [more](docs/api-at-a-glance-6.md), [more](docs/api-at-a-glance-7.md)
- [A mirror for each person](docs/a-mirror-for-each-person.md)
- [Processes](docs/processes.md), [more](docs/processes-2.md)
- [Teardown, and the idle timeout](docs/teardown-and-the-idle-timeout.md), [more](docs/teardown-and-the-idle-timeout-2.md), [more](docs/teardown-and-the-idle-timeout-3.md), [more](docs/teardown-and-the-idle-timeout-4.md)
