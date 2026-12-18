# adam-workspace: `Environment` rules

- `ExecSpec.env` is **never a secret**, so no secret is in an argument list, and an environment gives its processes
  none (ADR 0038). **Breaking (Rule 2):** `EnvSession::tool_path`, `secret_ref` and `SecretRef` are gone. An
  implementation that has them stops compiling until it removes them.
- `ExecSpec.background` is a **public field**: a struct literal stops compiling; constructors set it `false`. It says
  the process outlives its call. Its `ExecId` starts with `bg-` (`ExecId::is_background`, `BACKGROUND_PREFIX`,
  `exec_id_for`), and a pod's `adam-exec active-fg` does not count it, so a dev server never keeps the pod from being
  made again for a new slot. `LocalSession` ids are `local-<n>`, `bg-local-<n>`.
- `ExecSpec.hide` names variables of the caller's own environment the process must not see. `Local` passes them as
  `env_remove` and keeps the rest (`env_clear` false). An environment that starts a process with nothing of the
  caller's has nothing to hide and sets `env_clear`. A name in both `env` and `hide` is hidden.

[Release, seal and rebuild](environment-release.md)
