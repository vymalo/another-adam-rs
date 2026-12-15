# Runtime view

How a task moves through adam-rs: from the request to the events, through the life of a run, and between processes.

## The path of a task

A task is a run. A client talks JSON-RPC (or HTTP+JSON: the same handler, [below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#swagger-ui-and-the-rest-binding))
over HTTP to the server in `adam-a2a`, which hands the request
to a `TaskBackend` (`adam-a2a-runtime`); that starts or feeds a run in the `Runtime`. A worker advances
the run one step at a time and commits each step. The client sees progress as events on an SSE stream.

### Request in, events out

```mermaid
sequenceDiagram
    autonumber
    participant C as A2A client
    participant S as adam-a2a<br/>auth + JSON-RPC router
    participant H as BackendHandler<br/>adam-a2a
    participant B as RuntimeTaskBackend<br/>adam-a2a-runtime
    participant R as Runtime<br/>adam-runtime
    participant DB as Store<br/>Postgres
    participant K as BroadcastSink

    C->>S: POST / SendStreamingMessage<br/>Authorization: Bearer token
    S->>S: drop any client identity header,<br/>compare SHA-256 digests in constant time
    alt missing, wrong or duplicated credentials
        S-->>C: 401 + WWW-Authenticate: Bearer<br/>JSON-RPC error -32000
    end
    S->>H: request + trusted Caller (token-N) + A2A-Extensions header
    H->>H: Caller.extensions = the named extensions the card declares
    H->>H: validate: parts not empty, role ROLE_USER
    H->>B: submit(caller, message, task_id, context_id)
    B->>B: default_inbound(message) gives an Inbound<br/>conversation = subject:context id
    B->>B: a message that names a command is expanded here<br/>an MCP prompt asks its server with prompts/get<br/>refused as invalid params or unavailable, nothing stored
    B->>R: start(agent, inbound, conversation)
    R->>DB: open_run_for_conversation
    alt the conversation has an open run
        R->>DB: load_run, then commit_run with the message in the inbox
    else no open run
        R->>R: starter or agent init(input) gives the first state (an Envelope)
        R->>DB: create_run (Runnable, version 1)
        R->>K: emit Status(Runnable, started)
    end
    R-->>B: run id
    B->>R: view(run)
    R->>DB: load_run
    B-->>H: Task (submitted)
    H->>B: subscribe(caller, task id)
    B->>K: subscribe_run(run), attach to live events first
    B->>R: view(run), the snapshot, read after attaching
    B-->>C: SSE: snapshot (state submitted or working)
    Note over R,DB: Workers advance the run. See the next diagram.
    Note over K,B: a worker's first claim emits Status(Runnable, claimed): a re-read, and working
    loop until a terminal state or input-required
        par live events
            K-->>B: Progress, Custom or Artifact event
            B-->>C: SSE: status-update (working) or artifact-update
        and durable poll, every 2 s or when a Status event arrives
            B->>R: view(run)
            R->>DB: load_run
            B-->>C: SSE: status change or new artifact
        end
    end
    B-->>C: SSE ends after completed, failed, canceled or input-required
```

Rules this diagram cannot show:

* **Fail closed.** Only `GET /.well-known/agent-card.json`, `GET /healthz`, the docs (`GET /docs`, its files and
  `GET /openapi.json`, only with `A2A_BINDINGS=standard` and `A2A_DOCS=true`) and, when the card is signed, `GET /.well-known/jwks.json` are public; an
  empty token list rejects everything (`crates/adam-a2a/src/auth.rs`).
* **Errors are HTTP 200** with a JSON-RPC error object; the mapping is in [Errors](08-crosscutting-concepts.md#errors).
* **Ownership needs no side table**: the caller's subject is part of the run's conversation id
  (`subject:context id`). Someone else's task looks like one that does not exist.
* **A request names the extensions it wants; the card decides.** The handler passes the backend only the
  ones the card declares (`Caller::extensions`), so each extension is optional on both sides.
* **Streams survive restarts.** The snapshot comes from `Runtime::view` (the durable record) and is
  polled every 2 s; a `Status` event (a commit) makes the pump poll at once, so live events cut the
  latency and the interval is only the fallback for a change no event announced. A subscriber that attaches after the worker began
  first gets the run's recent live events from a bounded replay in `BroadcastSink` (the newest 64, none older
  than 30 s, dropped at each status change), so a step that started before it attached keeps its input; a
  repeat is possible and harmless. Dropping the SSE stream drops only the subscription; only `CancelTask` cancels.

Follow-ups, `referenceTaskIds`, steering, steps and streamed text are in the
[A2A server reference](../reference/a2a-server.md).

## The run lifecycle

`RunStatus` (`crates/adam-core/src/store/mod.rs`) has four values: `Runnable`, `Parked`, `Done`,
`Failed`.

```mermaid
stateDiagram-v2
    [*] --> Runnable: start, start_with_id, start_child or a continuing start, version 1

    Runnable --> Runnable: Continue, next turn
    Runnable --> Runnable: transient error with tries left, wake_at is now plus max of backoff and retry_after
    Runnable --> Runnable: lease expired, any worker re-claims and resumes from the last commit
    Runnable --> Runnable: Park requested but a message arrived during the step
    Runnable --> Parked: Park, with a timer or waiting for a message
    Runnable --> Done: Transition Done
    Runnable --> Failed: Transition Fail
    Runnable --> Failed: Permanent, NonDeterminism, or store Corrupt or Invalid
    Runnable --> Failed: transient error, tries used up
    Runnable --> Failed: unreadable state envelope
    Runnable --> Failed: cancel

    Parked --> Runnable: deliver, an inbound message
    Parked --> Runnable: timer due, step commits Continue
    Parked --> Parked: timer due, agent parks again
    Parked --> Done: timer due, Transition Done
    Parked --> Failed: timer due, a failure as above
    Parked --> Failed: cancel

    Done --> [*]
    Failed --> [*]
```

The lease is a separate lifecycle that a run goes through each time a worker takes it:

```mermaid
stateDiagram-v2
    [*] --> Unleased
    Unleased --> Leased: claim_due, run is due and has no unexpired lease
    Leased --> Leased: renew_lease every ttl/3 while the step runs
    Leased --> Unleased: release_lease after the commit, or after a rejected commit
    Leased --> Expired: worker died or hung, or renewal kept failing
    Leased --> Expired: store trouble while stepping, lease kept and not released
    Leased --> Expired: a step outlives its lease, for example a clock that jumped
    Expired --> Leased: claim_due by any worker (a pinned claim: by the run's owner, or by any pinned worker once the owner's lease ran out)
    Unleased --> [*]: run reached Done or Failed
```

* **What makes a run due.** `sched_at` is derived from status and `wake_at`
  (`adam_core::store::sched_at`):

  | Status | `wake_at` | Due |
  |---|---|---|
  | runnable | none | immediately |
  | runnable | set | at `wake_at` (retry backoff) |
  | parked | set | at `wake_at` (timers, `ctx.sleep`) |
  | parked | none | never; resumed by committing it back to runnable (approval, inbound message) |
  | done / failed | – | never |

* **Retries.** A transient step failure (or a panic) is committed `Runnable` with
  `wake_at = now + delay` and `attempt + 1`. The delay is the larger of the backoff and the error's
  `retry_after` (capped at 24 h). The policy is the failing step's own when it names one, else the
  runtime's, and the failures are counted per step's key: at that key's `max_attempts`, at 100
  consecutive failures whatever their keys, or for a class the policy does not retry, the run is `Failed`
  ([ADR 0061](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0061-a-step-names-its-retry-policy.md)).
* **A lease that lapses under a step.** The worker passes the run as `busy` in every `claim_due`, so the
  store never leases it to the same worker twice. Another worker may claim it; the CAS rejects the
  commit that comes second.
* **Store trouble.** `Corrupt` and `Invalid` fail the run (a row that can never be read must not be
  leased for ever); any other class commits nothing and keeps the lease.
* **Cancel.** `Runtime::cancel` commits `Failed` with `cancelled: <reason>`. A running step is told
  through its `CancelToken` (at once in the same process, within one poll from another). Model calls and
  the coder's commands listen to it.
* **Deliver.** `Runtime::deliver` appends to the inbox; a `Parked` run becomes `Runnable` at once. A
  step that asked for it (`Ctx::reopen_on_arrival`, which `LlmAgent` does) is not committed `Done` past
  an unread message; a child's `adam.run.finished` notice does not count (it only saves a waiting parent
  its timer).
* **Terminal states** are `Done` and `Failed`; `Store::purge_finished` deletes them with their journal, and its cutoff must be older than `SESSION_IDLE_DAYS`: a session reads closed after that idle time, and a purged latest round would make it read wrongly ([child runs](../reference/child-runs.md)).

How a run looks to an A2A client (`task_state`, `crates/adam-a2a-runtime/src/convert.rs`):

| Run | A2A task state |
|---|---|
| `Runnable`, version 1, no worker holds a lease | `submitted` |
| `Runnable`, version 1, a worker holds an unexpired lease (`RunView::claimed`) | `working` |
| `Runnable`, or `Parked` with a timer | `working` |
| `Parked` with no timer | `input-required` |
| `Done` | `completed` |
| `Failed` with an error that starts `cancelled: ` | `canceled` |
| `Failed` otherwise | `failed` |

`Runtime::view` reads the lease **before** the head, so a step that commits between the two reads is
never shown as `submitted` again. A front that holds only the starter claims nothing: its tasks stay
`submitted`. A task's id is derived, not random: `task_id_for(agent, caller, context, messageId)`
(`crates/adam-a2a-runtime/src/ids.rs`), so a repeated `SendMessage` reaches the task its first attempt made.

## Across processes: signals and events

With the front and the workers in different processes, they share only the database. Left alone, a
worker finds a new run at its next poll. `adam-notify-postgres` closes the gaps over `LISTEN`/`NOTIFY`
without changing who is right: every notification is a hint, and the run completes with the crate
removed, only later. Each process has one `PgNotify` listening on `{prefix}events` and
`{prefix}signals`; its `PgEventSink` is the runtime's event sink and its `PgNotifier` the notifier.

```mermaid
sequenceDiagram
    autonumber
    participant C as A2A client
    participant F as Front<br/>RuntimeTaskBackend + Runtime
    participant FN as Front PgNotify
    participant DB as PostgreSQL<br/>runs table and NOTIFY
    participant WN as Worker PgNotify
    participant W as Worker<br/>run_worker + Agent.step

    Note over F,W: adam-service serve wires one PgNotify per process,<br/>the component notify, in every role
    C->>F: SendStreamingMessage
    F->>DB: create_run (Runnable)
    F-)FN: publish Signal Runnable (queued, never waits)
    FN-)DB: pg_notify(signals, runnable)
    DB-)WN: NOTIFY signals
    WN->>W: Delivery Signal Runnable, for an agent this worker steps
    W->>W: notify_workers, the idle loop wakes
    W->>DB: claim_due
    W->>W: Agent.step, then ctx.emit Progress
    W->>WN: PgEventSink.emit: local BroadcastSink first, then queued
    WN-)DB: pg_notify(events, origin = worker, progress)
    DB-)FN: NOTIFY events
    FN->>F: origin is not ours: emit into the front's BroadcastSink
    F-->>C: SSE status-update, from the live subscription
    W->>DB: commit_run (Parked), emit Status
    Note over F,C: a Status event makes the subscription re-read the durable run
    C->>F: CancelTask
    F->>DB: commit_run (Failed, cancelled)
    F-)FN: publish Signal Finished, after firing its own local token
    FN-)DB: pg_notify(signals, finished)
    DB-)WN: NOTIFY signals
    WN->>W: Delivery Signal Finished
    W->>W: fire_cancel(run): ctx.cancelled() resolves in the step
```

* **Best effort.** `publish` and `emit` queue (1 024 items, then drop); a failed `pg_notify` drops its batch (up to `MAX_BATCH_ITEMS`, 32 items).
* **No echo.** Events carry the sender's id and the listener skips its own; signals have no origin.
* **Size.** PostgreSQL rejects a payload of 8000 bytes or more, so nothing over 7 999 is sent. An
  oversize `Status` loses the tail of its detail; an oversize `Step` crosses without its input and
  output; any other oversize event is dropped.
* **One connection of its own** held by the listener (outside the pool): no transaction-mode pooler in front of it.
* **MongoDB has no equivalent** on a standalone `mongod`, so it keeps polling.

The listener's lifecycle (`listen_loop` in `crates/adam-notify-postgres/src/lib.rs`). A `Resync` tells
subscribers that notifications may have been lost; the worker then polls at once and re-reads the runs
it is stepping.

```mermaid
stateDiagram-v2
    [*] --> Connecting
    Connecting --> Listening: connected and LISTEN active, Resync broadcast
    Connecting --> Reconnecting: connect or LISTEN failed
    Listening --> Listening: notification dispatched
    Listening --> Reconnecting: the connection ended (poll_message returned None or an error)
    Reconnecting --> Connecting: after the backoff, 100 ms doubling to 10 s
    Connecting --> [*]: stop, or the pool is closed
    Listening --> [*]: stop, or the pool is closed
    Reconnecting --> [*]: stop
```
