# adam-runtime

The durable agent-loop runtime: a run state machine, journaled side effects, leases, retries and workers. No Cargo
features, no environment variables at runtime.

## Where it sits

The core of the framework. It depends on [`adam-core`](../adam-core/README.md) for the store (`DynStore`), on
`adam-model` for token counts and on [`adam-session-link`](../adam-session-link/README.md) for the session-message
hook. The store, event sink and clock are swappable behind traits.

Agents implement `Agent` and become durable. The runtime commits every transition with a compare-and-swap on the
run's version, so a worker that dies loses nothing.

Consumers: [`adam-llm-agent`](../adam-llm-agent/README.md) (model and tool loops) and
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md) (runs over A2A).

## Pages

[Starting without stepping](docs/starting.md) · [Continuing a run](docs/continuing.md) ·
[A message while a run finishes](docs/reopen.md) · [Waiting up to a limit](docs/wait.md) ·
[Session configuration](docs/session-config.md) ·
[Session messaging](docs/session-messaging.md) · [Usage events and metrics](docs/events.md) ·
[Files by reference](docs/files.md)

`Runtime::owed_usage` and `ChildStarter::owed_usage` give the totals of the helpers a run has not
counted, and of their own helpers (`OwedUsage`), for a run that ended without counting them.

