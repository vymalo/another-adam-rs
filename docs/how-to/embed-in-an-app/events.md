# Embed: how events work

Part of [embed adam in an application](../embed-in-an-app.md).

`events(run)` is a stream of `EngineEvent`:

* `Live(RunEvent)`: a step, a piece of text, a status.
* `Behind { skipped }`: the reader lost events.
* `Snapshot(RunInfo)`: the run read from the store. It follows `Behind`. It is also first on a stream opened on a run that already waits for the person with nothing to say (a model switch).
* `Ended(RunInfo)`: the last item.

A live event is a prompt and the store is the truth. On a `Status`, call `get(run)` to learn whether the run waits and on what. The stream is bounded however slowly it is read. A file's bytes are withheld from it.

![A send, its events and its answer](events.svg)
