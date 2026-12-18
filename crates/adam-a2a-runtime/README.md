# adam-a2a-runtime

`RuntimeTaskBackend`: the `adam_a2a::TaskBackend` implemented over `adam_runtime::Runtime`, so any adam-rs agent can be served as an A2A agent.

It is the glue between [`adam-a2a`](../adam-a2a/README.md) (the backend seam) and [`adam-runtime`](../adam-runtime/README.md) (and through it the `Store`). [`adam-coder`](../adam-coder/README.md) uses it.

## Parts

- [File parts](docs/file-parts.md), and [data parts and references](docs/file-data-parts.md)
- [Question sets](docs/questions.md) (`questions/v1`) and [`sessionSend`](docs/session-send.md)
- [Listing tasks](docs/listing-tasks.md)
- [A run parked on the model](docs/model-park.md), and [messages to it](docs/model-park-messages.md)
- [Push notifications](docs/push.md)
- [Usage members](docs/usage.md): urgency, `billingId`, `responseId`
- Extensions: [prompt statement](docs/prompt-statement.md), [identity](docs/identity.md), [schedules](docs/schedules.md), [model pick and effort](docs/model-pick.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md).
