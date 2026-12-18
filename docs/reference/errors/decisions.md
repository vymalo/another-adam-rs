# Where each class decision is made

- **Retry** is in `adam-runtime` (`worker.rs`, [retry](retry.md)). A retryable model, workspace or ACP error becomes `AgentError::Transient` (via `ToolError::Transient` or `ToolError::Retryable` for a tool). It carries its class, `retry_after` and a tool's policy under `tool:<name>`. Anything else fails the call. In the coder a permanent tool failure is an error
  result the model sees, and the run goes on.
- **Conflict** retries at once, bounded: the commit, deliver, cancel and start loops try up to 16 times
  (`MAX_COMMIT_RETRIES`). Then `deliver`, `cancel` and `start` report `Contended`, and a worker drops its result with a
  warning.
- **The A2A code** is chosen at the trust boundary in two steps.
  1. `adam-a2a-runtime` maps a `RuntimeError` **by class** to a `BackendError` (`map_err`, `crates/adam-a2a-runtime/src/backend.rs`). `NotFound` becomes `TaskNotFound`, `Invalid` and `Rejected` become `InvalidParams`, the three retryable classes become `Unavailable`, the rest `Internal`.
  2. `adam-a2a` maps each `BackendError` to a code (`crates/adam-a2a/src/backend.rs`).

  The client gets a fixed sentence; the cause chain goes to the log. A `PushStoreError` takes the same road (`push_error`, `crates/adam-a2a/src/handler.rs`). `NotFound` is `TaskNotFound`, the rest `Unavailable` or `Internal`. The deliverer decides from the class and never tells a client. `-32002` comes from `BackendError::NotCancelable`, raised when
  `CancelTask` targets a task that is finished and not already canceled.
