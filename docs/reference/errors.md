# Errors

Each library defines its own error enum with `thiserror`. A variant says **what happened**; its
`ErrorClass` (from [`adam-error`](../../crates/adam-error/README.md)) says **what to do**. Retry loops,
the A2A error a client sees and the process exit code decide from the class, never from a variant.
Every enum implements `Classify` and its test matches every variant exhaustively, so a new variant
forces a class decision.

## On this page

* [Classes](#classes)
* [Which variant maps to which class](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#which-variant-maps-to-which-class)
* [What each class decides](#what-each-class-decides)
* [What the model is told](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#what-the-model-is-told)
* [Retry](#retry)
* [A busy model](#a-busy-model)
* [Admission refusals](#admission-refusals)
* [Exit codes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#exit-codes)
* [Rules for an error enum](#rules-for-an-error-enum)

## Classes

| Class | Meaning | Retry | Alert | A2A error (`adam-a2a`) | Exit code |
|---|---|---|---|---|---|
| `Transient` | may succeed later: network, 5xx, timeout, pool, crashed child | yes, with backoff | no | `-32603` "backend temporarily unavailable" | 69 |
| `RateLimited` | slow down; honour `retry_after()` (a model gateway's `429` is `ModelError::ModelBusy`, of this class: the agent waits the `Retry-After` and asks again, [see below](#a-busy-model)) | yes, after `max(backoff, retry_after)` | no | `-32603` "backend temporarily unavailable" | 69 |
| `Conflict` | lost an optimistic-concurrency race | yes, at once (bounded) | no | `-32603` "backend temporarily unavailable" | 69 |
| `Invalid` | the input is wrong; it never succeeds | no | no | `-32602` invalid params | 78 |
| `NotFound` | absent, or invisible to this caller | no | no | `-32001` task not found | 1 |
| `Rejected` | valid, but the target's state forbids it (finished, busy, exists) | no | no | `-32602` invalid params (`-32002` for a cancel) | 1 |
| `Unauthenticated` | credentials missing or refused | no | no | `-32603` "internal error" | 1 |
| `Unsupported` | the peer does not offer this (no enum maps here today) | no | no | `-32603` "internal error" | 1 |
| `Corrupt` | stored or received data breaks an invariant | no | **yes** | `-32603` "internal error" | 70 |
| `Internal` | a bug, or unclassified | no | **yes** | `-32603` "internal error" | 70 |

The A2A server answers every JSON-RPC error with HTTP 200 and an error object. A body that is not JSON
gets `-32700`, JSON that is not a request `-32600`, both with a null id. Over HTTP+JSON the same error is the HTTP status of
the A2A error (`-32001` is 404, `-32002`, `-32004` and `-32602` are 400, `-32603` is 500) with a `google.rpc.Status` body
whose `ErrorInfo` names it (`TASK_NOT_FOUND`, ...); a body that is not JSON is `PARSE_ERROR`, a query string that does not
parse `INVALID_PARAMS` ([the two bindings](a2a-server.md#two-bindings-one-handler)).

## What each class decides

```mermaid
flowchart LR
    subgraph classes["ErrorClass"]
        direction TB
        Transient
        RateLimited
        Conflict
        Invalid
        NotFound
        Rejected
        Unauthenticated
        Unsupported
        Corrupt
        Internal
    end

    Transient & RateLimited & Conflict --> retry["is_retryable: retry<br/>RetryPolicy backoff, or wake at retry_after"]
    Corrupt & Internal --> alert["should_alert: tell an operator"]

    Transient & RateLimited & Conflict --> a1["A2A -32603<br/>backend temporarily unavailable"]
    Invalid & Rejected --> a2["A2A -32602<br/>invalid params"]
    NotFound --> a3["A2A -32001<br/>task not found"]
    Unauthenticated & Unsupported & Corrupt & Internal --> a4["A2A -32603<br/>internal error"]

    Transient & RateLimited & Conflict --> x1["exit 69<br/>EX_UNAVAILABLE"]
    Invalid --> x2["exit 78<br/>EX_CONFIG"]
    Corrupt & Internal --> x3["exit 70<br/>EX_SOFTWARE"]
    NotFound & Rejected & Unauthenticated & Unsupported --> x4["exit 1"]
```

Where each decision is made:

* **Retry** is in `adam-runtime` (`worker.rs`). The model, workspace and ACP
  errors reach it through the agent: a retryable one becomes
  `AgentError::Transient` (directly in `LlmAgent` for a model error, or through
  `ToolError::Transient` or `ToolError::Retryable` for a tool), carrying its class and its `retry_after`, and,
  for a tool with a policy, that policy under the key `tool:<name>`. Anything else
  fails the call. In the coder, a permanent tool failure is an error result
  the model sees, and the run goes on.
* **Conflict** retries at once and is bounded: the runtime's commit, deliver,
  cancel and start loops try up to 16 times (`MAX_COMMIT_RETRIES`). Then
  `deliver`, `cancel` and `start` report `Contended`, and a worker drops its
  result with a warning.
* **The A2A code** is chosen at the trust boundary in two steps. First
  `adam-a2a-runtime` maps a `RuntimeError` **by class** to a `BackendError`
  (`map_err` in `crates/adam-a2a-runtime/src/backend.rs`): `NotFound` to
  `TaskNotFound`, `Invalid` and `Rejected` to `InvalidParams`, the three
  retryable classes to `Unavailable`, the rest to `Internal`. Then `adam-a2a`
  maps each `BackendError` to a code (`crates/adam-a2a/src/backend.rs`). The
  client gets a fixed sentence. The cause chain goes to the log, never to the
  client. A `PushStoreError` (the push-notification configs) takes the same road in
  `crates/adam-a2a/src/handler.rs` (`push_error`): `NotFound` is `TaskNotFound`, the rest a `BackendError`
  `Unavailable` or `Internal`; the deliverer decides from the class and never tells a client.
  `-32002` (task cannot be canceled) comes from
  `BackendError::NotCancelable`, which the backend raises when `CancelTask`
  targets a task that is finished and not already canceled.
* **The exit code** is chosen by `adam_coder::exit_code`
  (`crates/adam-coder/src/exit.rs`), which is `adam_service::exit_code_with`
  (`crates/adam-service/src/exit.rs`) plus the coder's own errors (a workspace, the agent
  files). It walks the `anyhow` chain from the
  outside in and takes the first match. A `ConfigError` is 78. A typed error
  (`StoreError`, `OpenAiConfigError`, `WorkspaceError`, `RuntimeError`,
  `StoppedUnexpectedly`) is decided by its class, as in the diagram. A panicked
  task is 70. A plain `std::io::Error` (a port that cannot bind, a directory
  that cannot be created) is 71. Anything else is 1. The process logs one
  structured line, `adam-agent failed`, with the whole cause chain and none of
  the process's secrets. The values are BSD `sysexits.h` numbers (*unverified*,
  see [Verified and unverified](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/architecture.md#verified-and-unverified)).

## Retry

The runtime retries a transition that fails with a `Transient` `AgentError` (its class `Transient`,
`RateLimited` or `Conflict`) with exponential backoff (`RetryPolicy`), waiting at least the error's
`retry_after()` (a provider's `Retry-After`, capped at 24 hours). The policy is the step's own when the
error carries one (`AgentError::with_retry`, `Ctx::step_retrying`; ADR 0061), else the runtime's; a policy
retries only the classes it lists (`retry_on`, all three by default), so an error of another class fails
the run at once. Failures are counted per step's key, under a ceiling of 100 consecutive failures, and
the messages name the key (``gave up after 3 attempts of `fetch` ``); see the
[adam-runtime README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#retries-per-step). Any other class fails the run. A store error while stepping is decided by class: `Corrupt` and
`Invalid` fail the run; everything else leaves the run to its lease and is logged with its class.

## A busy model

A model gateway whose slots are full answers HTTP `429` with a `Retry-After` (seconds or an HTTP date; else
`RateLimit-Reset`). `adam-model-http` maps it to `ModelError::ModelBusy { retry_after }`, class `RateLimited`, apart
from `NoCapacity` (a `503`, or a tier's `429` that speaks of capacity) and from `Refused` (a gateway refusal with a
problem type). A person's own rate limit on the same gateway cannot be told apart by status or headers, so every
plain `429` is read as busy.

`LlmAgent` does not use the step's generic retry for it. It waits **exactly** the `Retry-After` on a timer and makes
the same call again, as a bounded job: at most `ModelParking::busy_attempts` waits (default 5) and
`ModelParking::busy_cap` in all from the first busy answer (default 2 minutes), on the journaled clock. A wait that
would pass the cap is not started. With no `Retry-After`, or past a bound, the run fails with `the model is busy ...;
try again in a moment`. A cancel ends the wait at once and no further request is made. While it waits, the A2A task
is `working`, its status message reads `busy, you're in the queue`, and its metadata holds `adam.wait: "model_busy"`
and `adam.retry_after_secs`; the metadata is gone once the model answers.

## Admission refusals

A resource budget ([ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md))
refuses an ask with `adam_budget::Refused`, which implements `Classify` and adds **no class**:

| Refusal | Class | What happens |
|---|---|---|
| `Busy { pool, retry_after }`, `TokensPerMinute { retry_after }` | `RateLimited` | the run waits a short queue and then parks until `retry_after`, as it does at `max(backoff, retry_after)` (ADR 0061); never a failed run |
| `DiskFull { used, limit }` | `Rejected` | the person is asked to free space or raise the limit |
| `TooLarge { what, asked, limit }` | `Invalid` | refused, naming the limit and its value: the same ask never fits |

A model call whose seat is refused is a `ModelError::RateLimited` with the refusal's `retry_after`, so
the loop's existing park handles it; a request over the whole token rate is `ModelError::InvalidRequest`.
A tool call is never refused: it waits up to a minute and then runs anyway with a warning, because a run
never fails because a slot was busy (ADR 0065 decision 4).

A command's seat of `Pool::Processes` is refused as `Busy` after a minute: `commands::run_error` makes it a
retryable `RateLimited` tool error, which the step's retry policy handles. A command the operating system stops
for its memory, CPU time or file size is **not an error**: `ShellOutcome::stopped` is set and the result says
`stopped: memory limit 2 GB`. `adam_workspace::ConfineError` (`Unsupported`, `Invalid`) is a command that could not be
limited and was not started.

## Rules for an error enum

The rules a new or changed error enum must keep, the checks a reviewer makes: [errors, for agents](../../.agents/docs/reference/errors.md#rules-for-an-error-enum).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md):

- [Which variant maps to which class](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#which-variant-maps-to-which-class)
- [What the model is told](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#what-the-model-is-told)
- [Exit codes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#exit-codes)
