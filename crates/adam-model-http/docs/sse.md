# adam-model-http: bodies and SSE

- `read_body` and `BoundedBody` cap a body at 16 MiB (`MAX_BODY_BYTES`). `transport_error` tells a timeout, a failed TLS handshake and an unreachable endpoint apart.
- `sse::{SseParser, Limits, deltas}` caps a line at 1 MiB, an event at 4 MiB and a stream at 64 MiB. Each is a `Protocol` error before the buffer grows past it.
- The wire's `SseDecoder` (`push`, `push_last`, `remaining`, `finish`, and `DONE`: `[DONE]` for chat completions, none for the others) turns a body into `ModelDelta`s. A stream ends with one `Finished` or one `Err`. The idle timeout is `Transient`.
