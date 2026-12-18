# Breaking changes

- `CodeWorkspace::after_write` is a **new required method**. An implementation with nothing to do returns
  `Ok(String::new())`. The coder's `ToolEnv` and the testkit's `DirWorkspace` have it.
- `CommandWorkspace::guard` and `after_run` are **new required methods** (step 5c-1). A workspace that
  watches nothing returns `Ok(Box::new(Unwatched))` and `Ok(String::new())`. `refusal_note` and
  `missing_tool_answer` are provided.
- `ShellOutcome` has a new field `stopped: Option<Stopped>`: a literal needs `..Default::default()`.
  `RunError` has two new variants, `Busy(Refused)` and `Confine(ConfineError)` (ADR 0065 slice 3): a `match`
  needs both arms. `commands::run_error` maps `Busy` to a retryable `RateLimited`, so a busy pool never fails a run.
- `CommandWorkspace::governor` is provided (default `None`). `PersonDir::with_governor` attaches one; with
  `adam_confine::Sandbox` the commands run in the ADR 0116 sandbox and are refused when it cannot be made.

`CommandWorkspace` itself was additive: an implementation of `CodeWorkspace` alone is unchanged.
