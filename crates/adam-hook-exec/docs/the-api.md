# The API

The adapter is one `Plugin`: every deciding point the program is configured at becomes one `event`
request, every event it subscribes to becomes one `observe` request, and the program answers one JSON
line per request with a verdict (`continue`, `rewrite`, `deny`, `ask`, `stop`). The verdict is the
loop's as if it were compiled: recorded in the step it affects, so **a replay asks no program
again**. The wire format is [the protocol page](../../../docs/reference/hooks-protocol.md).

## The API
