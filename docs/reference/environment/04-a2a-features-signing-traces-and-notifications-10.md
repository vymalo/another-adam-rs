# Optional a2a features, signing, traces and notifications (10)

Metrics ride the same variable and the same switch (`adam.runs`, a counter of committed transitions labelled by the run's state; `adam.tool.duration`, a histogram of a tool call's latency labelled by the tool's registered name; `adam.llm.tokens`
and `adam.llm.duration`, a model call's tokens by direction and its latency, labelled by the alias the call was
made to; `adam.store.busy` and `adam.store.next_due_seconds`, the store's activity with no labels at all): with an
endpoint set, the process's meter exports to
`{endpoint}/v1/metrics` on a periodic reader (15 s); unset, nothing is built. A label is one of the crate's closed
sets (`adam_otel::labels`), so a metric names a run's state or a declared tool, never a person, an id or an amount.

A value the crate refuses is **one warning line and tracing stays off**, never an exit: a trace is not a reason
an agent fails. With the endpoint set, the spans the runtime writes (`adam.run`, `adam.child`) are exported; a
failed export is the SDK's own log line and never a run's failure. `adam-egress` and `adam-git-sandbox` write
events, not spans, so their log lines stay in the JSON layer.
