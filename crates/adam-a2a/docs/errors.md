# Errors of `adam-a2a`

`BackendError` implements `adam_error::Classify` and maps to one A2A error each.

| Variant | Class | The client sees |
|---|---|---|
| `TaskNotFound` (also another caller's task) | `NotFound` | `-32001` |
| `NotCancelable` | `Rejected` | `-32002` |
| `UnsupportedOperation` (a message to a finished task) | `Rejected` | `-32004` |
| `InvalidParams` | `Invalid` | `-32602` with the message |
| `Unavailable { message, source }` | `Transient` | `-32603` "backend temporarily unavailable" |
| `Internal { message, source }` | `Internal` | `-32603` "internal error" |

The server is the trust boundary. For `Unavailable` and `Internal` the client gets only the fixed
message; the log gets the whole chain. Build them with `BackendError::unavailable(msg)` or
`internal(msg)`, then `.with_source(err)`. Only `Unavailable` is retryable.

`push::PushStoreError` (`NotFound`, `Conflict`, `Unavailable`, `Internal`) is what the push store
reports. The handler turns it into `TaskNotFound` or a `BackendError`, and the deliverer decides
from its class. Malformed bodies get the binding's own error envelope, not a `BackendError`.
