# adam-model-openai: errors

- **Transport.** A failure is `Transient` and keeps the `reqwest` error as its `source`. A connection that could not be made (refused, no route, no DNS) is `Unreachable`, also `Transient`, with the message `the model endpoint could not be reached`. A timeout and a failed TLS handshake (a `rustls::Error` anywhere in the chain) stay `Transient`. A body that is not JSON is `Protocol`. A message never repeats its source.
- **Stops short.** A response that ends early is `Transient`, so the runtime retries. Examples: a stream or `[DONE]` with no `finish_reason`, or a last chunk or body cut off mid-JSON.
- **Fails fast.** A *complete* chunk that is not JSON, and a complete non-streamed body whose choice has no `finish_reason` (absent or `null`), are `Protocol`. A server that never sends it fails at once, not after every retry.

**Visible change:** a refused connection's message was `transient model error: connection failed`. It is now the message above.

Statuses map in [`adam-model-http`](../../adam-model-http/docs/errors.md).
