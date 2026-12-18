# adam-model-oauth: behaviour

![the sign-in states](states.svg)

A successful renewal keeps `SignedIn`. The states are `Phase` in `src/lib.rs`.

- **Discovery.** The device and token endpoints come from `{issuer}/.well-known/openid-configuration` and must be on the issuer's origin. One elsewhere signs the process out before anything is sent. Redirects are never followed.
- **The person decides.** A code is asked for once per process. A denied or expired code, or a refused renewal, makes every later call `ModelError::Auth`. A new code needs a restart. An issuer that does not answer is transient: the next call asks again.
- **Polling** follows the server's `interval` (5 s if none, at least 1 s). `slow_down` adds 5 s (RFC 8628 §3.5). A poll with no answer is retried until the code expires.
- **A call waits** for the sign-in at most `sign_in_wait`, then fails transient and the runtime retries. The error never carries the code.
- **Renewal** runs `renew_before` the expiry (`expires_in`, 300 s if absent), one at a time. A rotated refresh token replaces the old. An unanswered renewal keeps the current token while valid. After a `401` the next call renews and the client retries once.
- **Only `Bearer`.** A `DPoP` token signs the process out: proofs are a host's own provider.
- **Secrets.** The device code, access token and refresh token are `SecretString`s in memory only: never in a file, log, error, command environment or journal. One process, one sign-in: two processes sharing a rotating refresh token would sign each other out.
