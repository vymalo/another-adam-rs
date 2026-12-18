# Use (2)

| Item | What |
|---|---|
| `verify(keys, token, Expect, now)` | One assertion: strict base64url, the fixed header (`EdDSA`, `person+jwt`, a `kid`), the signature (RFC 8032, strict), the claims (all present, none unknown, bounded), `iss` and `aud` byte for byte, `exp` and `iat` within 30 seconds. `none`, HMAC and every other algorithm are refused whatever key they name. Returns `Claims` or the first `AssertionError` |
| `KeySource`, `KeyCache` | The published keys (an `adam_core::turn::KeySet`) and how long they are kept: 5 minutes (`KEY_TTL`), fetched again at most once in 10 seconds (`MIN_REFRESH`). One fetch runs at a time. A set that cannot be had, or is older than the TTL, is never used: the cache is unavailable and the gate fails closed |
| `PersonGate::read` | The mode (`off`, `optional`, `required`), the checks above, `jti` equal to the message id, `thr` equal to the thread of the thread-tools grant when the message carries one. Returns the `VerifiedPerson`, `None` for no person, or a `Refusal` |
| `VerifiedPerson` | The facts the run keeps: the pseudonym `sub` and the state of the GitHub link. `facts()` writes them for the run's context, `from_facts()` reads them back. `Debug` prints neither |
