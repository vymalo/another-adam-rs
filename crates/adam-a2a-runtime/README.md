# adam-a2a-runtime

`RuntimeTaskBackend`: [`adam-a2a`](../adam-a2a/README.md)'s `TaskBackend` implemented over
[`adam-runtime`](../adam-runtime/README.md) (and its `Store`), so any adam-rs agent can be served as
an A2A agent. [`adam-coder`](../adam-coder/README.md) uses it.

## Listing tasks

`TaskBackend::list` is one indexed read per page (`Store::list_runs`, `count_runs`), scoped to
`<subject>:` (or `<subject>:<context>`; a `:` in a subject is escaped), newest update first, id
breaking ties, continued by `adam-a2a`'s `PageToken` (the last task's position, never an offset).

The A2A state is derived, not stored (`failed` and `canceled` are both a failed run). A `status`
filter keeps only runs whose state matches, reading at most `MAX_SCAN` (500) per page: a rare filter
gives a short page and a token that continues. `totalSize` is exact with no filter or for `completed`,
an upper bound otherwise. Another agent's runs and unreadable records are not listed.

A task in a list can show lower totals than `GetTask` when it was cancelled or failed with helpers it
had not counted; use `GetTask` for the record ([why](docs/usage-and-push.md#task-totals-of-a-cancelled-or-failed-task)).

## Tests

`cargo test -p adam-a2a-runtime` runs alone. Its dev-dependencies ask for `adam-a2a`'s `standard` bindings; `push` asks for `server` only.

## Pages

| Page | Covers |
|---|---|
| [Inbound messages](docs/inbound.md) | file and data parts |
| [Question sets](docs/questions.md) | `questions/v1`, `sessionSend` |
| [Approvals](docs/approvals.md) | `approvals/v1` |
| [Identity](docs/identity.md) | `identity/v1` person gate |
| [Parked runs](docs/parked-runs.md) | a run waiting on the model, resume |
| [Extensions](docs/extensions.md) | schedules, memory, resources, model and effort picks, prompt statement |
| [Sources](docs/sources.md) | the `sources` artifact of a completed task |
| [Usage and push](docs/usage-and-push.md) | `usage/v1` members, push storage |

`resources/v1` (ADR 0117): `Resources`, `admission_usage` and `resources_report` send the process's pools (`adam-budget`'s `Usage`) to the callers a deployment names, while a task works. See [Extensions](docs/extensions.md).

Detail on the wire is in [the A2A server reference](../../docs/reference/a2a-server.md).
