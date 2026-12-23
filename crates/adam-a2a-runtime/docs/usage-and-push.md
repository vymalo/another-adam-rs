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

## Task totals of a cancelled or failed task

A run adds a helper's totals to its own when it takes the helper's answer or ends. A cancelled or
failed run does neither for the helpers it still owes. A read of its task adds their tokens and
`sandbox` time, and those of their own helpers, as each helper's state holds them now (ADR 0032).
Nothing is written.

| Read | Totals | Extra cost for a cancelled or failed task |
|---|---|---|
| `GetTask`, the answer to `CancelTask`, the first frame of `SubscribeToTask` | with the helpers | one record read per helper, at most 200 |
| `ListTasks` | what the run counted | none |

A task in a list can show lower totals than `GetTask` when it was cancelled or failed with helpers it
had not counted; use `GetTask` for the record. A helper that cannot be read is left out, with a
warning; the task is still served. A round a person started is not added. A call still in flight is
not in the totals yet. A completed task is read as before.

A parent that counts a helper which ended without counting its own helpers adds those too, to its
own state, so every read of the parent holds them, `ListTasks` included.

Tests: `tests/child_sessions.rs`.

## Push notifications

The `Store` keeps configs and delivery progress (`push_put`, `push_list`, `push_delete`,
`push_claim_due`, `push_commit`; see [`adam-core`](../../adam-core/README.md)). `StorePushStore` maps
`adam_a2a::push::PushStore` onto them. The agent name scopes the claims, so two agents on one
database never deliver each other's. An unreadable config is given up on (`GaveUp`); an unreadable
cursor starts over (at least once). Run
`PushSupport::new(Arc::new(backend.push_store()), policy).deliverer(Arc::new(backend), options)`
beside the server (`adam-service` does). Mechanism and lifecycle: ADR 0030.
