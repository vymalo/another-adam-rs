# Where it sits

An **adapter** of two ports of [`adam-runtime`](../../adam-runtime/README.md):
`EventSink` (`PgEventSink`) and `Notifier` (`PgNotifier`). It is a separate crate
because the store must not depend on the runtime
([`adam-store-postgres`](../../adam-store-postgres/README.md) stays the store). It
publishes over any `deadpool_postgres::Pool`, normally the one the store already
uses, and listens on a connection of its own built from the same
[`adam-postgres`](../../adam-postgres/README.md) `PgConfig` (a pooled client can
never receive a notification). The conformance suite is
[`adam-notify-testkit`](../../adam-notify-testkit/README.md).
MongoDB has no equivalent here: a standalone `mongod` has no change streams, so
[`adam-store-mongodb`](../../adam-store-mongodb/README.md) keeps polling.

Without it, processes share only the store: a worker finds a run another
process started at its next poll (250 ms by default), and a cancel issued in
one process reaches a step running in another at the step's next cancel poll
(1 s by default). With it, both are immediate, and a front's SSE subscription sees
`Progress` of a run a worker steps as it happens.
