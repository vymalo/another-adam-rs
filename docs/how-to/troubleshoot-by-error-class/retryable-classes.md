# Troubleshoot: the retryable classes

Part of [troubleshoot by error class](../troubleshoot-by-error-class.md). Client sees `-32603` "backend temporarily
unavailable"; exit 69.

| Class | Meaning | What to do |
|---|---|---|
| `Transient` | may work later: a network error, 5xx, timeout, full pool, crashed child | **Wait.** The runtime retries with backoff. If it persists, a dependency is down (database, gateway, git host). A pod exiting 69 at start cannot reach its database: check `DATABASE_URL` |
| `RateLimited` | a provider or budget said slow down | **Wait.** The step retries after at least the provider's time; the run fails only when attempts run out ([retry](../../reference/errors/retry.md)). Admission refusals never fail a run. If constant, raise the quota or lower the load ([admission](../../reference/errors/admission-refusals.md)) |
| `Conflict` | two writers raced and this one lost | **Usually nothing:** the loser retries at once, up to 16 times, then drops its result with a warning. Many in a row point at contention (*unverified*): [read the run](../read-a-stuck-run.md), check clocks and worker ids |
