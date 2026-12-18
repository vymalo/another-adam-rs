# Use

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
