# Behaviour worth knowing

* **Discovery on the issuer's origin.** The device and token endpoints come from
  `{issuer}/.well-known/openid-configuration` and must be on the issuer's origin; one elsewhere signs the process out
  before anything is sent to it. Redirects are never followed.
* **The person decides.** A code is asked for once per process. A denied or expired code, or a refused renewal, signs
  the process out: every later call is `ModelError::Auth`, and a new code needs a restart. The issuer not answering
  (discovery, the code request) is transient: the sign-in goes back to `Idle` and the next call asks again.
* **Polling** follows the server's `interval` (5 s when it gives none, at least 1 s); `slow_down` adds 5 s (RFC 8628
  §3.5); a poll that gets no answer is retried until the code expires.
* **A call waits for the sign-in** at most `sign_in_wait`, then fails with a transient error that the runtime retries.
  The error never carries the code: the code goes to the prompt only.
* **Renewal.** `renew_before` the access token's expiry (from `expires_in`, 300 s when absent), one renewal at a time
  (a lock), with the refresh token; a renewal that returns a new refresh token replaces the old one, since issuers
