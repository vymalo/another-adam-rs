# Errors

A Unix-only test says why. It reads `/proc`, plants a named pipe in a directory, copies a link to `/etc/passwd`, or
checks the execute bit.

## Errors

`WorkspaceError` implements `adam_error::Classify` (see
[`adam-error`](../../adam-error/README.md)).

| Variant | Class |
|---|---|
| `Auth`, `NoPerson` | `Unauthenticated` |
| `NotFound`, `NoDefaultBranch` | `NotFound` |
| `Invalid` | `Invalid` |
| `Transient { message, source }` | `Transient` |
| `RateLimited { retry_after }` | `RateLimited` |
| `Conflict` (the run id is bound to another repository; a slot name is taken; the remote is not empty; the host refused a merge by its own rules) | `Rejected` |
| `Corrupt` | `Corrupt` |
| `Unsupported` (the platform cannot do it: on Windows, copying a symbolic link into a repository) | `Unsupported` |
| `Git`, `Http`, `Io` | `Internal` |
