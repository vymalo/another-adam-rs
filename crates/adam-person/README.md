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
| `PersonGate::read_with_ticket` | `read`, and with the `Ticket` of the message: its assertion, its thread and when it ends. The caller gives it to `PersonAccess::hold` and to nothing else. `Debug` prints none of it |
| `PersonAccess` | The access check (ADR 0072, the second slice). `hold(ticket)` keeps the assertion of the person's newest message in memory until it ends (at most `MAX_HELD`, 1024, persons). `check(sub, owner, name, Need::Read or Need::Write)` redeems a lease of the person's GitHub token once for the job (`LeaseSource`), renews it `RENEW_BEFORE` (30 seconds) before it ends, asks the host (`RepoAccess`) and returns `Ok(())` or an `AccessRefusal` |
| `LeaseSource`, `Lease`, `LeaseError` | The lease of the token: the orchestrator's `POST {iss}/thread-tools/{thread}/person/lease` in a deployment (`adam_service::HttpLeases`), a double in a test. `Lease` holds the token as a `SecretString`. `LeaseError`: `Refused`, `JobOver`, `NotLinked`, `NeedsRelink`, `Unavailable` (class `Transient`) |
| `RepoAccess`, `RepoAccessError` | The question to the code host: may the holder of this token read or write `owner/name`? The GitHub one is `adam_code_host_github::GitHubRepoAccess`. `Ok(false)` for a repository the person cannot see. `Unreachable` and `TokenRejected` are errors, and the check refuses on both |
| `AccessRefusal` | Closed, with `Classify`: `NoPerson`, `NoAssertion`, `Lease`, `Host`, `NotAllowed(Need)`. The text names no token, key or host |
| `Refusal` | Closed, with `Classify`: `Missing`, `Unauthenticated`, `NotThisMessage`, `OtherPerson` (class `Unauthenticated`) and `KeysUnavailable` (class `Transient`). The text says that the person is not verified and never which check failed |

## What it does not do

* It does not log the assertion, write it to disk or put it in a context. `PersonGate::read` lets only `VerifiedPerson` leave; `read_with_ticket` also lets the `Ticket` leave, for `PersonAccess::hold`, which keeps it in memory until it ends.
* It does not remember a `jti`. One assertion is for one message id, and a message that is sent again carries the same id.
* It does not write a token or an assertion to disk, a log, a context or a span, and `Debug` prints neither.
* It does not fall back. A person who is not held, a lease that is refused, a GitHub that cannot be asked and a token GitHub rejects are all refusals. The credential of the GitHub App is never used in place of the person's.

## The assertion is held in memory, in one process

The lease needs the assertion of the job's message, and the assertion lives 5 minutes. `PersonAccess` keeps it in the memory of the process that read the message. A process that reads no message (the worker of a split deployment, or a process that started after the message) holds none and refuses every check. A job that outlives its assertion cannot lease again, and the next message of the person starts a new lease. Both are limits of the contract (`the-lease.md`, "Limits"), not choices of this crate.

## Tests

`cargo test -p adam-person --features testkit`. The vectors of the orchestrator's contract are in `tests/assertion.rs`,
and the minter of the `testkit` feature writes them byte for byte (`our_minter_writes_the_orchestrators_bytes`).

The `testkit` feature adds `StaticLeases` (a lease source with one token that can be made to refuse), `StaticRepos` (a code host that lists what one token may do, can be stopped and counts its questions) and `ticket`. It also adds three helpers for the tests of a crate that builds on this one. `StaticKeys` is a key source with keys in
memory, a fetch counter and a switch that makes it fail. `ManualClock` and `Minter` complete it. It is never on in a binary.
