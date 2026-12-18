# Where it sits

The core of the framework. It depends on [`adam-core`](../../adam-core/README.md)
for the store (`DynStore`), on `adam-model` for the token counts of a call and
on [`adam-session-link`](../../adam-session-link/README.md) for the session-message
hook: the store, the event sink and the clock are swappable behind traits. Agents implement `Agent` and become durable; the runtime
commits every transition with a compare-and-swap on the run's version, so a
worker that dies loses nothing. Consumers:
[`adam-llm-agent`](../../adam-llm-agent/README.md) (an `Agent` for model/tool
loops) and [`adam-a2a-runtime`](../../adam-a2a-runtime/README.md) (serves runs
over A2A).

## A session's configuration
