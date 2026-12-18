# Where a run's processes run: the environment port (3)

* `ExecSpec.env` is **never a secret**, so no secret is ever in an argument list, and an environment gives its processes none
  (ADR 0038). **Breaking change of the port
  (Rule 2):** `EnvSession::tool_path`, `EnvSession::secret_ref` and `SecretRef` are gone; their only use was to bring the coder's
  OpenCode and the model key into an environment. An implementation that still has them stops compiling until it removes them.
* `ExecSpec.background` (a **public field**: a struct literal of `ExecSpec` stops compiling; the constructors set it `false`) says the process is meant to outlive its call. The `ExecId` an environment makes for it starts with `bg-` (`ExecId::is_background`, `BACKGROUND_PREFIX`, `exec_id_for`), and a pod's `adam-exec active-fg` does not count it, so a development server never keeps the pod from being made again for a new slot. `LocalSession` ids are `local-<n>`, `bg-local-<n>`.
* `ExecSpec.hide` names variables of the caller's own environment that the process must not see (the caller's secrets).
  `Local` passes them as `env_remove` and keeps the rest of the environment (`env_clear` false); an environment that starts
  a process with nothing of the caller's has nothing to hide and sets `env_clear`. A name in both `env` and `hide` is hidden.
