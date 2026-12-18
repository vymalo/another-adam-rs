# Logs

**Labels are types.** [`labels`] holds the closed sets the instruments use: `RunState` (the four states of
`adam_core::store::RunStatus`, held to them by a test), `StorePool` (the store adapter whose pool the
`adam.store.pool.*` instruments describe), and a `Name` for the names a deployment declares (a tool, a
model alias), which accepts only `[a-z0-9._-]`, at most 64 bytes. A value outside a set cannot be built, so a
backend's cardinality is what the deployment planned for, and no id, token or amount can travel as a label by
accident. The shape check is not a secret filter — a token can have a name's shape — so what keeps a secret out is the
set, never a value at hand.

## Logs

The process's `tracing` events become OTLP log records on the same switch (ANR-1348): with an endpoint set, a
batch processor posts them to `{endpoint}/v1/logs`, and with none nothing is built.
