# Where it sits

Below the **wires** of the model port in [`adam-model`](../../adam-model/README.md)
(ADR 0097,
slice W0): [`adam-model-openai`](../../adam-model-openai/README.md) (chat completions) today, and the
Responses and Messages wires after it. It was `adam-model-openai`'s HTTP; moving it out changed no
behaviour. It depends on `adam-model` only (the types, `ModelCredentials`, `ModelError`), never on
a wire, and a host that talks one wire links this crate once.

```mermaid
flowchart LR
    wire["a wire crate<br/>(body, events)"] --> http["adam-model-http"]
    http --> model["adam-model<br/>(ModelCredentials, ModelError)"]
    http --> reqwest["reqwest + rustls"]
```

## API at a glance
