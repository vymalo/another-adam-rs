# The rules

- **Not a plugin point: the command environment.** A command's environment is
  `adam_workspace::ExecHook`, composed by `adam_workspace::HookedEnvironment` (ADR 0050, decision 13,
  slice H10), and not a `Plugin` method: it sees an `ExecSpec` and needs no `Ctx`, store or secret,
  and keeping it there means this crate depends on neither the workspace nor the loop. `HidingEnvironment`
  is one such hook; `exec` stays a reserved event namespace.
- **Fail closed.** A hook that errors, panics or misses its deadline never lets the call or the message
  through: the set answers a `HookError` and the caller refuses. A panic is `Invalid` (a buggy plugin is
  not unlucky); a deadline is `Transient`.
- **A transient failure is retried** `HookLimits::retries` times in the same step, then refused.
- **Order is declaration order**, and a decision short-circuits the rest of the set. The one exception is
  an `Ask` at `before_tool` (slice H8): a call a person approves runs, so every plugin after the one that
  asked has its say, and a refusal among them wins. `adam-llm-agent` parks the run on the question;
  `approval.asked` and `approval.answered` are the two `EventKind`s an observer reads about it.
