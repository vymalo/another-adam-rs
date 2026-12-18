# adam-budget

The resource budget and the admission port: what a process may use at once, and the permit that gives a share
back (ADR 0065, slice 2). A pure crate: no I/O, no wall clock.

![The budget flows from the deployment ceiling, lowered by folder and person, into an Ask; the Admission port answers with a Permit that is freed on drop, or a Refused.](docs/admission.svg)

Two rules a caller relies on:

1. **A ceiling is lowered, never raised.** Build it once at the deployment; combine a folder's or person's
   budget with `Budget::lower` (the smaller of every field). `Budget::UNLIMITED` is its identity. The disk
   reserve is the exception: the stricter wins, and a ratio is kept when it cannot be compared.
2. **A share is given back by dropping its permit.** There is no release call.

| Item | Purpose |
|---|---|
| `Budget` | one ceiling: runs, tool calls, processes, git, MCP servers, model calls, token rate, a command's memory and CPU, disk, reserve, a conversation's share. Built by `Budget::builder()` |
| `Pool` | `Runs`, `ModelCalls`, `ToolCalls`, `Processes`, `Git`, `McpServers`, `CommandMemory` (MiB) |
| `Admission` | the port: `admit(Ask) -> Result<Permit, Refused>`, `snapshot() -> Usage`. `DynAdmission` is `Arc<dyn Admission>` |
| `Permit` | a share, released on drop (cancel or panic too) |
| `Refused` | `Busy`, `TokensPerMinute` (`RateLimited`: park and retry at `retry_after`), `DiskFull` (`Rejected`: ask the person), `TooLarge` (`Invalid`) |
| `Limit` | `Unlimited` or `AtMost(n)`: **an absent limit is not zero**; `AtMost(0)` closes a pool on purpose |

Implementation: [`adam-admission-local`](../adam-admission-local/README.md), checked by
[`admission_conformance!`](../adam-admission-testkit/README.md). [More API](docs/api.md).
