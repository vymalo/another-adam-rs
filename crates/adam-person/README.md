# adam-person

Who a message was sent for, as the `identity/v1` A2A extension
(`https://agents.vymalo.com/a2a/extensions/identity/v1`) says it. The orchestrator puts a short-lived signed assertion
in each message. The agent checks it against keys the orchestrator publishes.

The contract is [`docs/api/person-v1.md`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/person-v1.md)
of another-agentic-system. It wins over this page. This repository's side is ADR 0072.

The crate holds no key of its own and no HTTP client. It checks, caches and decides; the source of the keys is a trait
(`KeySource`). The HTTP one is `adam_service::HttpKeys`: `GET`, no redirect, 5 seconds, at most 16 KiB, a JWKS with no private member.
A process that cannot build its client stops with `ServeError::PersonKeys` (exit 78) instead of serving without the check.

## Use

```rust
use std::sync::Arc;
use adam_person::{PersonGate, PersonMode, Presented};

let gate = PersonGate::new(PersonMode::Required, issuer, audience, Arc::new(keys /* impl KeySource */));
let person = gate
    .read(Presented { activated, assertion, message_id, thread })
    .await?;               // Ok(Some(person)), Ok(None) for no person, or a Refusal
```

| Item | What |
|---|---|
| `verify(keys, token, Expect, now)` | One assertion: strict base64url, the fixed header (`EdDSA`, `person+jwt`, a `kid`), the signature (RFC 8032, strict), the claims (all present, none unknown, bounded), `iss` and `aud` byte for byte, `exp` and `iat` within 30 seconds. `none`, HMAC and every other algorithm are refused whatever key they name. Returns `Claims` or the first `AssertionError` |
| `KeySource`, `KeyCache` | The published keys (an `adam_core::turn::KeySet`) and how long they are kept: 5 minutes (`KEY_TTL`), fetched again at most once in 10 seconds (`MIN_REFRESH`). One fetch runs at a time. A set that cannot be had, or is older than the TTL, is never used: the cache is unavailable and the gate fails closed |
| `PersonGate::read` | The mode (`off`, `optional`, `required`), the checks above, `jti` equal to the message id, `thr` equal to the thread of the thread-tools grant when the message carries one. Returns the `VerifiedPerson`, `None` for no person, or a `Refusal` |
| `VerifiedPerson` | The facts the run keeps: the pseudonym `sub` and the state of the GitHub link. `facts()` writes them for the run's context, `from_facts()` reads them back. `Debug` prints neither |
| `Refusal` | Closed, with `Classify`: `Missing`, `Unauthenticated`, `NotThisMessage`, `OtherPerson` (class `Unauthenticated`) and `KeysUnavailable` (class `Transient`). The text says that the person is not verified and never which check failed |

## What it does not do

* It does not keep the assertion, log it or put it in a context. Only `VerifiedPerson` leaves it.
* It does not remember a `jti`. One assertion is for one message id, and a message that is sent again carries the same id.
* It does not ask GitHub who may read a repository, and it does not redeem the lease of the person's token. That is the next slice of issue #121.

## Tests

`cargo test -p adam-person --features testkit`. The vectors of the orchestrator's contract are in `tests/assertion.rs`,
and the minter of the `testkit` feature writes them byte for byte (`our_minter_writes_the_orchestrators_bytes`).

The `testkit` feature adds three helpers for the tests of a crate that builds on this one. `StaticKeys` is a key source with keys in
memory, a fetch counter and a switch that makes it fail. `ManualClock` and `Minter` complete it. It is never on in a binary.
