# The API catalogue

`catalog` serves `GET` and `HEAD /.well-known/api-catalog` (ADR 0103,
[the reference](../../../docs/reference/api-catalog.md)). `Catalog::from_section(section, prefix, defaults)` checks a `CatalogSection`
over the `CatalogDefaults` the host derives and writes the answer once. `ServerOptions::with_catalog` mounts it: the path is public
for every method, and the route answers `405` to what it does not serve. A refusal is a `CatalogError` of class `invalid`, naming the key
and never the value.

## Errors

`BackendError` implements `adam_error::Classify` (see
[`adam-error`](../../adam-error/README.md)), and converts to one A2A error each.

| Variant | Class | A2A error the client sees |
|---|---|---|
| `TaskNotFound` (also another caller's task) | `NotFound` | `-32001` task not found |
| `NotCancelable` | `Rejected` | `-32002` task not cancelable |
| `UnsupportedOperation` | `Rejected` | `-32004` unsupported operation: a message to a task that has finished (A2A's error for it) |
| `InvalidParams` | `Invalid` | `-32602` invalid params, with the message |
| `Unavailable { message, source }` | `Transient` | `-32603` "backend temporarily unavailable" |
| `Internal { message, source }` | `Internal` | `-32603` "internal error" |
