# Breaking changes (2)

* `ShellOutcome` has a new field `stopped: Option<Stopped>` and `RunError` two new variants, `Busy(Refused)` and
  `Confine(ConfineError)` (ADR 0065 slice 3): a literal `ShellOutcome` needs `..Default::default()`, and a `match` over
  `RunError` needs the two arms (`commands::run_error` maps them: `Busy` is a retryable `RateLimited` tool error, so a
  busy pool never fails a run). `CommandWorkspace::governor` is **provided** (default `None`), so no implementation breaks. `PersonDir::with_governor` attaches one to the local agent's directory: with `adam_confine::Sandbox` as its `Confine` the commands run in the sandbox of ADR 0116 (and are refused when it cannot be made).

**Not a break:** `CommandWorkspace` itself (step 5b) was additive: an implementation of `CodeWorkspace` alone is
unchanged; only a workspace that serves commands implements it.
