# adam-person

Who a message was sent for, as the `identity/v1` A2A extension (`https://agents.vymalo.com/a2a/extensions/identity/v1`)
says it. The orchestrator puts a short-lived signed assertion in each message. The agent checks it against keys the
orchestrator publishes.

The contract is [`person-v1.md`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/person-v1.md) of
another-agentic-system, and it wins over this page. This repository's side is ADR 0072.

The crate holds no key and no HTTP client. It checks, caches and decides. The keys come from a trait (`KeySource`);
the HTTP one is `adam_service::HttpKeys` (`GET`, no redirect, 5 seconds, at most 16 KiB, a JWKS with no private
member). A process that cannot build its client stops with `ServeError::PersonKeys` (exit 78) rather than serve
without the check.

```rust
use std::sync::Arc;
use adam_person::{PersonGate, PersonMode, Presented};
let gate = PersonGate::new(PersonMode::Required, issuer, audience, Arc::new(keys /* impl KeySource */));
let person = gate
    .read(Presented { activated, assertion, message_id, thread })
    .await?;               // Ok(Some(person)), Ok(None) for no person, or a Refusal
```

It never logs the assertion or writes it to disk, a context or a span. It does not remember a `jti`: one assertion is
for one message id. It does not fall back: an unheld person, a refused lease and an unreachable GitHub are all
refusals, and the GitHub App's credential never stands in for the person's.

[The gate](docs/gate.md) · [Access and leases](docs/access.md) · [Tests](docs/tests.md)
