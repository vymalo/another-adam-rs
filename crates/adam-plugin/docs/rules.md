# adam-plugin: rules

- **Fail closed.** A hook that errors, panics or misses its deadline never lets the call or message through: the set
  answers a `HookError` and the caller refuses. A panic is `Invalid` (a buggy plugin is not unlucky). A deadline is
  `Transient`, retried `HookLimits::retries` times in the same step, then refused.
- **Declaration order**, and a decision short-circuits the rest. The exception is `Ask` at `before_tool` (H8): a call a
  person approves runs, so every later plugin has its say and a refusal among them wins. `adam-llm-agent` parks the run
  on the question. `approval.asked` and `approval.answered` are the `EventKind`s an observer reads.
- **The command environment is not a plugin point.** It is `adam_workspace::ExecHook`, composed by `HookedEnvironment`
  (ADR 0050 decision 13, H10). It sees an `ExecSpec` and needs no `Ctx`, store or secret, so this crate depends on
  neither the workspace nor the loop. `HidingEnvironment` is one such hook. `exec` stays a reserved event namespace.
