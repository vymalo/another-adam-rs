# A call on the signed binding

```mermaid
sequenceDiagram
  accTitle: A first-party caller sends a large message to an adam agent on the signed binding
  participant O as First-party caller
  participant A as adam agent
  participant R as Runtime
  O->>A: POST /rpc/procedure.sendStreamingMessage, signed stream, chunks of at most 1 MiB, inner CBOR
  A->>A: check the declared total, then verify each chunk
  A-->>O: refusal, see the table
  A->>R: the decoded call, the caller's stamp
  R-->>A: task events
  A-->>O: the answer form, then a CBOR sequence of stream responses
```

| Refusal | When |
|---|---|
| `415` | not the compact signed wire |
| `413` | declared total over the limit, or the stream passes it |
| `401` | bad signature, unknown key or replay |
| `503` | the replica's body budget is spent (with `Retry-After`) |
| `400` | malformed CBOR |
