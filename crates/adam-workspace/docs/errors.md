# adam-workspace: errors

`WorkspaceError` implements `adam_error::Classify` ([`adam-error`](../../adam-error/README.md)).

| Variant | Class |
|---|---|
| `Auth`, `NoPerson` | `Unauthenticated` |
| `NotFound`, `NoDefaultBranch` | `NotFound` |
| `Invalid` | `Invalid` |
| `Transient { message, source }` | `Transient` |
| `RateLimited { retry_after }` | `RateLimited` |
| `Conflict` (run id bound to another repository, slot name taken, remote not empty, host refused a merge by its own rules) | `Rejected` |
| `Corrupt` | `Corrupt` |
| `Unsupported` (the platform cannot: on Windows, copying a symbolic link into a repository) | `Unsupported` |
| `Git`, `Http`, `Io` | `Internal` |

`EnvError`: `Unavailable`, `Lost` and `Timeout` are `Transient`. `Config`, `Refused` and `Build` are `Invalid` (the
repository's configuration or the request is at fault). `Io` is `Internal`. `Hook` takes its class from the hook's
`ExecHookError` (`Variable` is `Invalid`; `Failed` carries the hook's class). No variant carries a secret. `Build`
carries the end of the build's output, which the caller scrubs.

Only `Transient` and `RateLimited` are retryable. The `GitHub` code host
([`adam-code-host-github`](../../adam-code-host-github/README.md)) answers HTTP 429, and a 403 GitHub marks as a rate
limit, with `RateLimited`. `retry_after` is `Retry-After`, else the time until `x-ratelimit-reset`, capped at one
hour. HTTP 5xx and transport failures are `Transient`, with the `reqwest` error as `source` (URL removed). No message or source carries the token.
