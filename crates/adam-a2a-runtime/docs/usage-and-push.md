# Usage members and push storage

## `usage/v1` call report

Optional members, all additive (the URI stays `usage/v1`) and left out, never `null`, when absent.
Task `totals` never carry them.

| Member | Holds |
|---|---|
| `urgency` | `asked`, the serving `mechanism`, and a `note` (`served`, `cause`) only when adam ran the call more immediately, so dearer, than asked (ADR 0098). Words come from `Urgency::as_str`, so a new variant reaches the wire unchanged |
| `billingId` | the gateway's `billing_id`, at most 128 bytes; a call not debited has none |
| `responseId` | the provider's response id (`resp_...`), at most 128 bytes, for `GET /openai/v1/responses/{id}/context`. Only the Responses wire stores it; a compaction summary call has none |

Tests: `src/usage.rs`.

## Push notifications

The `Store` keeps configs and delivery progress (`push_put`, `push_list`, `push_delete`,
`push_claim_due`, `push_commit`; see [`adam-core`](../../adam-core/README.md)). `StorePushStore` maps
`adam_a2a::push::PushStore` onto them. The agent name scopes the claims, so two agents on one
database never deliver each other's. An unreadable config is given up on (`GaveUp`); an unreadable
cursor starts over (at least once). Run
`PushSupport::new(Arc::new(backend.push_store()), policy).deliverer(Arc::new(backend), options)`
beside the server (`adam-service` does). Mechanism and lifecycle: ADR 0030.
