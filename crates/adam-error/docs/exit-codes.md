# Exit codes

`ErrorClass::is_retryable()` is true for `Transient`, `RateLimited` and `Conflict`;
`is_permanent()` is its opposite; `should_alert()` is true for `Corrupt` and `Internal`.

## Exit codes

Binaries walk the `anyhow` chain for the root cause and exit with a sysexits.h code: 78
(`EX_CONFIG`) for a configuration error, 69 (`EX_UNAVAILABLE`) for a transient dependency
failure at boot such as an unreachable Postgres, 71 (`EX_OSERR`) for an OS error such as a
listener that cannot bind, 70 (`EX_SOFTWARE`) for an internal error, and 1 otherwise.

## Rules for an error enum

* `#[derive(Debug, thiserror::Error)] #[non_exhaustive]`, and `impl Classify`.
* A message describes its own layer only. Never interpolate a `#[source]` into it: `report()`
  prints the chain, so a message that also printed its source would appear twice.
* Wrap a foreign error as `#[source] source: BoxError`; wrap an in-workspace error with
  `#[from]`. Where a variant has no lower error, do not invent one.
* Test every `Classify` impl with an exhaustive `match` over the variants, so a new variant
  forces a class decision.
* Flatten (`report`, `to_string`) only at a trust or persistence boundary: the journal, a
  response to a client, a log line.
