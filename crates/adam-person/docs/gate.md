# adam-person: the gate

| Item | What |
|---|---|
| `verify(keys, token, Expect, now)` | one assertion: strict base64url, the fixed header (`EdDSA`, `person+jwt`, a `kid`), the strict RFC 8032 signature, the claims (all present, none unknown, bounded), `iss` and `aud` byte for byte, `exp` and `iat` within 30 seconds. `none`, HMAC and every other algorithm are refused. Returns `Claims` or the first `AssertionError` |
| `KeySource`, `KeyCache` | the published keys (`adam_core::turn::KeySet`), kept 5 minutes (`KEY_TTL`), refetched at most once in 10 seconds (`MIN_REFRESH`), one fetch at a time. A set that cannot be had, or is past the TTL, is never used: the gate fails closed |
| `PersonGate::read` | the mode (`off`, `optional`, `required`), the checks above, `jti` equal to the message id, `thr` equal to the thread-tools grant's thread when the message has one. Returns `VerifiedPerson`, `None`, or a `Refusal` |
| `VerifiedPerson` | the pseudonym `sub` and the state of the GitHub link. `facts()` and `from_facts()` move it through the run's context. `Debug` prints neither |
| `Refusal` | closed, `Classify`: `Missing`, `Unauthenticated`, `NotThisMessage`, `OtherPerson` (`Unauthenticated`), `KeysUnavailable` (`Transient`). The text never says which check failed |
